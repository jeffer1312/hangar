//! Entrada pelo Connect, com os mesmos passos do celular: Google ou código no e-mail e, em "Outras formas de entrar", a
//! senha. Provado o e-mail, este computador entra na conta e os dela entram no app. A convidada entra pela máquina que guarda o cofre
//! dela, para a senha nunca passar pelo serviço.
use super::*;
use super::account_machines::{Standing, link_this_computer, split_host, standing_label};
use super::accounts::LoginPort;
use super::connect::ConnectReply;
use super::servers::ServerEntry;
use hangar_connect_client::{AccountSession, CONNECT_SERVICE_URL, Code, ConnectClient, ConnectMachine, DeviceKey, DeviceStatus, MachineEntry,
    NameLookup, ReqwestTransport, SignInResult, SignedIn, Transport, VaultServer, install_code, normalize_name};
use serde::{Deserialize, Serialize};
use std::sync::{LazyLock, Mutex};

/// Enquanto este computador espera a liberação, o status é relido neste intervalo: o serviço não avisa.
const RECHECK: Duration = Duration::from_secs(3);
/// Leituras seguidas sem resposta do Hangar deste computador até a tela dizer; a procura continua.
const UNREAD_LIMIT: u32 = 3;

/// O que fica no disco, só legível pelo dono: o id desta instalação (dá o código da liberação), a conta e, fora dela,
/// a credencial deste computador. Sair apaga a conta e deixa a credencial: entrar de novo na mesma conta não pede
/// outra liberação.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Saved {
    install_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    account: Option<SavedAccount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device: Option<SavedDevice>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct SavedAccount {
    name: String,
    /// O que a tela mostra: quem entra pelo e-mail tem um nome de conta sorteado.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    email: Option<String>,
    session: AccountSession,
}

impl SavedAccount {
    fn label(&self) -> String { self.email.clone().unwrap_or_else(|| self.name.clone()) }
}

/// A credencial vale só na conta e no serviço em que nasceu.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct SavedDevice { name: String, service_url: String, key: DeviceKey }

impl Saved {
    /// Guarda a conta; a credencial dela, quando tem, passa a ser a deste computador.
    fn keep(&mut self, account: Option<SavedAccount>) {
        if let Some(account) = &account && let Some(key) = &account.session.device {
            self.device = Some(SavedDevice { name: account.name.clone(), service_url: account.session.service_url.clone(), key: key.clone() });
        }
        self.account = account;
    }

    /// O serviço respondeu o estado da credencial. Revogada não volta: a conta fica (a tela mostra a perda do acesso),
    /// e a próxima entrada nela pede outra liberação.
    fn answered(&mut self, account: SavedAccount, status: DeviceStatus) {
        self.keep(Some(account));
        if status == DeviceStatus::Revoked { self.device = None; }
    }

    /// A credencial conferida, quando muda o que está guardado. A resposta vale só para a sessão que a pediu: a de outra conta
    /// misturaria as duas.
    fn rechecked(&self, session: AccountSession, status: DeviceStatus) -> Option<Self> {
        let account = self.account.clone().filter(|account| account.session.token == session.token)?;
        let mut saved = self.clone();
        saved.answered(SavedAccount { session, ..account }, status);
        (saved != *self).then_some(saved)
    }

    fn device_for(&self, name: &str, service_url: &str) -> Option<DeviceKey> {
        self.device.as_ref().filter(|d| d.name == name && d.service_url == service_url).map(|d| d.key.clone())
    }
}

fn saved_path() -> Option<PathBuf> { Some(appearance::dir()?.join("connect-account.json")) }

fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }

/// Sem gerador seguro não há id, e sem id o pedido não sai: a liberação seria conferida só pelo nome do computador.
/// `Err`: o código para o diário.
fn install_id_from(random: std::io::Result<[u8; 16]>) -> Result<String, &'static str> {
    random.map(|bytes| hex(&bytes)).map_err(|_| Code::ConnectSecureRandomUnavailable.as_str())
}

/// O arquivo guardado. Arquivo que existe e não foi lido nunca passa por primeiro acesso: a conta e a credencial
/// deste computador podem estar nele.
enum Loaded { Missing, Read(Saved), Unreadable(&'static str) }

fn parse_saved(read: std::io::Result<Vec<u8>>) -> Loaded {
    match read {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Loaded::Missing,
        Err(_) => Loaded::Unreadable("read_failed"),
        Ok(bytes) => serde_json::from_slice(&bytes).map_or(Loaded::Unreadable("parse_failed"), Loaded::Read),
    }
}

fn load_saved() -> Loaded {
    match saved_path() {
        Some(path) => parse_saved(std::fs::read(path)),
        None => Loaded::Unreadable("no_config_dir"),
    }
}

/// De onde a entrada começa. `Some(código)`: o arquivo não foi lido, a tela avisa e ele só é regravado quando a pessoa
/// entrar.
fn starting_point(loaded: Loaded) -> (Saved, Option<&'static str>) {
    match loaded {
        Loaded::Read(saved) => (saved, None),
        Loaded::Missing => (Saved::default(), None),
        Loaded::Unreadable(code) => (Saved::default(), Some(code)),
    }
}

/// Gravações em ordem: uma resposta atrasada não grava por cima da conta mais nova.
static WRITTEN: Mutex<u64> = Mutex::new(0);
static NEXT_WRITE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn write_saved(generation: u64, saved: &Saved) -> std::io::Result<()> {
    let mut last = WRITTEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if generation < *last { return Ok(()); }
    *last = generation;
    let path = saved_path().ok_or_else(|| std::io::Error::other("sem pasta de configuração"))?;
    let dir = path.parent().ok_or_else(|| std::io::Error::other("caminho sem pasta"))?;
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension("tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)] {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        options.mode(0o600);
    }
    let bytes = serde_json::to_vec(saved).map_err(std::io::Error::other)?;
    std::io::Write::write_all(&mut options.open(&tmp)?, &bytes)?;
    std::fs::rename(&tmp, &path)
}

pub(super) fn device_name() -> String { format!("Hangar desktop {}", super::invite::device_label()) }

pub(super) type Client = Arc<ConnectClient<ReqwestTransport>>;

/// A credencial com o identificador da máquina, quando ela respondeu.
pub(super) async fn entered(entry: MachineEntry) -> (MachineEntry, Option<String>) {
    let machine_id = api::route::machine_id_at(&entry.base_url, &entry.token).await;
    (entry, machine_id)
}

pub(super) fn new_client() -> Result<Client, String> {
    ReqwestTransport::new(reqwest::Client::builder()).map(|transport| Arc::new(ConnectClient::new(transport).on_warning(crate::log_line)))
        .map_err(|error| failure_text(&error, false))
}

/// A frase de cada falha pelo código do cliente. Nome desconhecido e senha recusada têm uma frase só, e rede tem a dela:
/// máquina fora do ar nunca aparece como senha errada.
pub(super) fn failure_text(error: &hangar_connect_client::Error, creating: bool) -> String {
    let key = match error.code() {
        Code::CredentialsMismatch => "login_credentials_mismatch",
        Code::ConnectCodeMismatch => "connect_email_code_wrong",
        Code::ConnectEmailInvalid => "connect_email_invalid",
        Code::ConnectEmailTaken => "connect_email_taken",
        Code::ConnectEmailUnavailable => "connect_email_unavailable",
        Code::NetworkFailed => "connect_error_network",
        Code::ConnectTooManyAttempts | Code::SyncTooManyAttempts => "connect_error_limit",
        Code::SyncInsecure | Code::SyncUnavailable | Code::SyncRequestFailed | Code::SyncVaultUnreadable => "login_guest_unavailable",
        Code::ConnectDeviceDenied => "connect_error_denied",
        Code::ConnectApprovalExpired => "connect_error_expired",
        Code::ConnectTokenLost => "connect_error_token_lost",
        Code::ConnectSecureRandomUnavailable => "connect_error_secure_random",
        Code::ConnectDevicePending => "connect_error_device_pending",
        Code::ConnectDeviceRevoked => "connect_error_device_revoked",
        Code::ConnectDeviceRequired => "connect_error_device_required",
        Code::ConnectGoogleUnavailable => "connect_error_google_unavailable",
        Code::ConnectSameLogin => "connect_error_same_login",
        _ => match error.status() {
            Some(401) if !creating => "login_credentials_mismatch",
            Some(409) if creating => "connect_error_name_taken",
            Some(400) if creating => "connect_account_rules",
            // A nova senha da recuperação fora da regra.
            Some(422) => "connect_account_rules",
            Some(403) => "connect_error_inactive",
            Some(status) if status < 500 => "connect_error_refused",
            _ => "connect_error_unavailable",
        },
    };
    tr_shared(key, &[])
}

/// Quem é dono da máquina da convidada, pelo host do Connect (`<máquina>.<conta>.hangar.dev.br`); fora dele, o host.
fn guest_owner(base_url: &str) -> String {
    let host = url::Url::parse(base_url).ok().and_then(|url| url.host_str().map(str::to_owned)).unwrap_or_else(|| base_url.to_owned());
    match split_host(&host) {
        Some((_, account)) => tr_shared("login_guest_owner", &[("owner", account)]),
        None => host,
    }
}

/// O botão de criar só acende com algo que parece e-mail; quem confere de verdade é o código.
pub(crate) fn looks_like_email(text: &str) -> bool {
    let text = text.trim();
    match text.split_once('@') {
        Some((local, domain)) => !local.is_empty() && !domain.contains('@') && !text.chars().any(char::is_whitespace)
            && domain.split('.').count() >= 2 && domain.split('.').all(|part| !part.is_empty()),
        None => false,
    }
}

/// Falha das chamadas de e-mail e recuperação. Serviço antigo, sem essas rotas, responde 404: é envio indisponível.
pub(super) fn email_failure(error: &hangar_connect_client::Error) -> String {
    if error.status() == Some(404) { tr_shared("connect_email_unavailable", &[]) } else { failure_text(error, false) }
}

/// Trocar o e-mail é provado pela senha atual: recusa aqui é a senha atual errada, não "conta ou senha".
pub(super) fn change_email_failure(error: &hangar_connect_client::Error) -> String {
    if error.code() == Code::CredentialsMismatch { tr_shared("connect_error_wrong_password", &[]) } else { email_failure(error) }
}

/// O código do e-mail: 6 dígitos, aceitando espaço no meio (como vem colado do e-mail).
pub(crate) fn email_code(text: &str) -> Option<String> {
    let code: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    (code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())).then_some(code)
}

/// "Esqueci a senha": convidado (`Ok(false)`) não pede nada ao serviço, porque a senha dele mora na máquina do dono. Nome
/// desconhecido pede igual: a tela nunca diz se a conta existe.
async fn reset_request<T: Transport>(client: &ConnectClient<T>, login: &str) -> Result<bool, String> {
    if let NameLookup::Guest { .. } = client.lookup_name(CONNECT_SERVICE_URL, login).await.map_err(|error| failure_text(&error, false))? {
        return Ok(false);
    }
    client.request_password_reset(CONNECT_SERVICE_URL, login).await.map(|()| true).map_err(|error| email_failure(&error))
}

/// O que "Continuar" fez com o e-mail: o pedido do código, ou a senha (convidada, ou serviço de antes do código).
#[derive(Debug, PartialEq)]
enum CodeRequest { Sent(String), Guest, Password }

/// O nome é procurado antes: a senha da convidada mora na máquina do dono, e um código abriria outra conta para ela.
async fn request_code<T: Transport>(client: &ConnectClient<T>, email: &str) -> Result<CodeRequest, String> {
    let text = |error: hangar_connect_client::Error| failure_text(&error, false);
    if let NameLookup::Guest { .. } = client.lookup_name(CONNECT_SERVICE_URL, email).await.map_err(text)? { return Ok(CodeRequest::Guest); }
    match client.request_login_code(CONNECT_SERVICE_URL, email).await {
        Ok(id) => Ok(CodeRequest::Sent(id)),
        Err(error) if error.status() == Some(404) => Ok(CodeRequest::Password),
        Err(error) => Err(text(error)),
    }
}

/// O nome deste vínculo na conta; sem nome aproveitável, um que o serviço aceita.
pub(super) fn link_name(name: &str) -> String { Some(super::connect::machine_label(name)).filter(|name| !name.is_empty()).unwrap_or_else(|| "computador".to_owned()) }

/// O Hangar daqui existe e não respondeu, então não foi ligado à conta.
fn here_unreachable() -> String {
    let name = super::invite::computer_name().unwrap_or_else(|| tr("connect_computer_this"));
    tr_shared("mobile_status_machine_unreachable", &[("name", &name)])
}

fn enter_label(n: usize) -> String {
    if n == 1 { tr_shared("login_guest_enter_one", &[]) } else { tr_shared("login_guest_enter_many", &[("n", &n.to_string())]) }
}

/// A entrada de uma máquina no app, da conta ou da convidada: o endereço com a credencial que a entrada deu, como a rota
/// já guarda o Connect salvo como endereço.
fn server_entry(id: String, label: String, address: String, token: String) -> ServerEntry {
    ServerEntry { id, label, address, token, ..Default::default() }
}

#[derive(Default)]
enum Stage {
    #[default]
    Form,
    /// O navegador está com a entrada pelo Google; largar a etapa fecha a porta do retorno.
    Google { _port: LoginPort },
    /// O código de entrada foi ao e-mail.
    LoginCode { request_id: String, email: String },
    /// Este computador espera a liberação da conta; `revoked`: a conta tirou o acesso dele.
    Release { label: String, session: AccountSession, revoked: bool },
    /// "Você entrou": os computadores da conta entrando no app (`AccountWatch`). `hold`: conta que acabou de nascer sem
    /// computador nenhum, e a pessoa pode ter outra; este só é ligado a ela no Continuar. `note`: por que este ficou de fora.
    Entered { label: String, hold: bool, note: Option<String> },
    /// O mesmo `hold` fora do primeiro acesso: o servidor da tela só é ligado à conta nova no Continuar.
    NewAccount { label: String },
    Guest { user: String, servers: Vec<VaultServer>, picked: Vec<String> },
    /// A conta acabou de nascer: o código que foi ao e-mail. A senha fica só aqui, para o Reenviar.
    ConfirmEmail { name: String, session: AccountSession, email: String, password: String },
    /// "Esqueci a senha". `sent`: o login para o qual o código saiu; `guest`: o nome é de convidado.
    Reset { sent: Option<String>, guest: bool },
}

/// `email` serve à entrada pelo código e à conta nova; `code`, aos códigos de entrada, de confirmação e de
/// recuperação; a recuperação usa `user` e `password` (a nova).
struct Form { user: Entity<InputState>, password: Entity<InputState>, email: Entity<InputState>, code: Entity<InputState>,
    _subscriptions: Vec<Subscription> }

/// A tela fora do primeiro acesso que pede a conta para ligar um servidor: a página do Connect ou o assistente.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum LinkPlace { Page, Setup }

#[derive(Default)]
pub(in crate::app) struct SignIn {
    form: Option<Form>,
    /// `None`: o cartão do primeiro acesso.
    place: Option<LinkPlace>,
    creating: bool,
    others: bool,
    /// Pedido em voo; resposta de outro número é de uma tela que já saiu.
    seq: u64,
    busy: bool,
    error: Option<String>,
    stage: Stage,
    saved: Option<Saved>,
    /// A conta guardada já foi retomada nesta abertura do app.
    resumed: bool,
    /// A sessão acabou de provar o e-mail (código ou Google), e um registro novo entra liberado.
    proven: bool,
    /// O e-mail ainda não tinha conta.
    created: bool,
    /// Entrou agora, e não por conta guardada: só aí este computador é ligado a ela.
    fresh: bool,
    /// Quantas leituras não acharam o Hangar deste computador respondendo.
    unread: u32,
    /// Um cliente para a entrada inteira, releituras da espera incluídas: cada um abre as próprias conexões.
    client: Option<Client>,
    /// A gravação falhou e a tela já disse: as releituras da espera regravam a cada volta e não repetem o aviso.
    save_warned: bool,
    /// Criar conta em voo: o e-mail e a senha, que a etapa do código leva para o Reenviar.
    signup: Option<(String, String)>,
}

impl SignIn {
    /// Fora do formulário a entrada segue na tela mesmo depois que a primeira máquina entrou na lista.
    pub(super) fn in_flow(&self) -> bool { self.place.is_none() && (!matches!(self.stage, Stage::Form) || self.busy) }

    /// O e-mail foi provado e este aparelho está sendo registrado na conta.
    pub(super) fn proven(&self) -> bool { self.proven }

    /// A tela "Você entrou" está aberta.
    pub(super) fn entered(&self) -> bool { matches!(self.stage, Stage::Entered { .. }) }
}

enum Reply {
    Signed(Result<SignInResult, String>, String),
    /// O endereço do Google, para o navegador.
    OpenBrowser(String),
    CodeSent(String, Result<CodeRequest, String>),
    /// Entrou pelo Google ou pelo código do e-mail, que aí se sabe qual é.
    Proven(Result<SignedIn, String>, Option<String>),
    /// O serviço é de antes da entrada pelo Google.
    NoGoogle,
    /// Com o e-mail da conta, quando ela tem um.
    Device(Result<(AccountSession, DeviceStatus, Option<String>), String>),
    /// A sessão da conta caiu (401 do serviço): a entrada volta ao formulário.
    Ended,
    /// Etapa do código do e-mail: confirmado ou, com `resent`, o código pedido de novo.
    EmailCode { resent: bool, result: Result<(), String> },
    /// O código da recuperação saiu para o login; `Ok(false)`: é convidado.
    ResetSent(String, Result<bool, String>),
    /// Senha trocada: a sessão e o nome de verdade da conta (o login pode ter sido o e-mail).
    ResetDone(Result<(AccountSession, String), String>),
}

/// `install_id`: só o pedido novo o leva; sem ele esse pedido não sai e a falha volta à tela. `proven`: a sessão acabou de
/// provar o e-mail; a credencial guardada que não está liberada é trocada por um registro novo, que nasce liberado.
async fn check_device<T: Transport>(client: Result<Arc<ConnectClient<T>>, String>, session: AccountSession, install_id: Result<String, String>, proven: bool,
    email: Option<String>) -> Reply {
    let client = match client { Ok(client) => client, Err(error) => return Reply::Device(Err(error)) };
    let fail = |error: hangar_connect_client::Error| if error.status() == Some(401) { Reply::Ended } else { Reply::Device(Err(failure_text(&error, false))) };
    let mut session = session;
    let known = match &session.device {
        Some(key) => match client.device_status(&session, key).await {
            Ok(status) if status == DeviceStatus::Approved || !proven => Some(status),
            Ok(_) => None,
            // 404: o pedido venceu sem resposta (ou a conta não o conhece): vale um pedido novo.
            Err(error) if error.status() == Some(404) => None,
            Err(error) => return fail(error),
        },
        None => None,
    };
    let status = match known {
        Some(status) => status,
        None => {
            let install_id = match install_id { Ok(id) => id, Err(error) => return Reply::Device(Err(error)) };
            session.device = None;
            match client.register_device(&session, &device_name(), Some(install_id.as_str())).await {
                Ok((key, status)) => { session.device = Some(key); status }
                Err(error) => return fail(error),
            }
        }
    };
    // Só enfeita a tela: sem resposta, ela mostra o nome da conta.
    let email = match email { Some(email) => Some(email), None if status != DeviceStatus::Approved => None, None => client.account_email(&session).await.ok().and_then(|email| email.email) };
    Reply::Device(Ok((session, status, email)))
}

/// A credencial deste app conferida fora da tela de entrada: o pedido que venceu, e a sessão sem credencial, ganham um novo.
/// `None`: sem resposta, e nada muda.
pub(super) async fn recheck_device<T: Transport>(client: Arc<ConnectClient<T>>, session: AccountSession, install_id: String) -> Option<(AccountSession, DeviceStatus)> {
    // O e-mail já está guardado; com um aqui, ele não é perguntado de novo.
    match check_device(Ok(client), session, Ok(install_id), false, Some(String::new())).await {
        Reply::Device(Ok((session, status, _))) => Some((session, status)),
        _ => None,
    }
}

impl Hangar {
    /// A entrada pelo Connect aparece no primeiro acesso (nenhuma máquina guardada) e segue até a rodada terminar.
    pub(super) fn sign_in_shown(&self) -> bool { self.sign_in.in_flow() || self.servers.iter().all(|s| s.ephemeral) }

    pub(super) fn sign_in_others_open(&self) -> bool { self.sign_in.others && self.sign_in_has_others() }

    /// No meio da entrada pelo Google ou pelo código, e depois dela, não há outra forma a oferecer.
    pub(super) fn sign_in_has_others(&self) -> bool { !matches!(self.sign_in.stage, Stage::Google { .. } | Stage::LoginCode { .. } | Stage::Entered { .. }) }

    /// Com "Outras formas de entrar" recolhido o endereço não está na tela: o foco vai para o e-mail, senão
    /// a pessoa digitaria num campo escondido. `false` quando quem chamou deve focar o campo dele.
    pub(super) fn sign_in_takes_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.sign_in_shown() || self.sign_in.others { return false; }
        self.sign_in_ensure(window, cx);
        if let Some(form) = self.sign_in.form.as_ref() { form.email.update(cx, |input, cx| input.focus(window, cx)); }
        true
    }

    fn sign_in_spawn<F, Fut>(&mut self, window: &mut Window, cx: &mut Context<Self>, work: F)
    where F: FnOnce(async_channel::Sender<Reply>) -> Fut, Fut: Future<Output = ()> + Send + 'static {
        let tx = self.sign_in_channel(window, cx);
        self.runtime.spawn(work(tx));
    }

    fn sign_in_channel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> async_channel::Sender<Reply> {
        self.sign_in.seq += 1;
        let seq = self.sign_in.seq;
        let (tx, rx) = async_channel::unbounded();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(reply) = rx.recv().await {
                if this.update_in(cx, |this, window, cx| this.sign_in_reply(seq, reply, window, cx)).is_err() { break; }
            }
        }).detach();
        tx
    }

    fn sign_in_store(&mut self, account: Option<SavedAccount>, window: &mut Window, cx: &mut Context<Self>) {
        self.sign_in_save(|saved| saved.keep(account), true, window, cx);
    }

    fn sign_in_client(&mut self) -> Result<Client, String> {
        if let Some(client) = &self.sign_in.client { return Ok(client.clone()); }
        let client = new_client()?;
        self.sign_in.client = Some(client.clone());
        Ok(client)
    }

    /// `on_screen`: a gravação vem do que a pessoa fez, e a falha também aparece na tela; a da abertura vai só ao diário.
    fn sign_in_save(&mut self, change: impl FnOnce(&mut Saved), on_screen: bool, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.sign_in.saved.get_or_insert_with(|| starting_point(load_saved()).0);
        change(saved);
        let (copy, generation) = (saved.clone(), NEXT_WRITE.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        let (done, written) = futures::channel::oneshot::channel();
        self.runtime.spawn_blocking(move || { let _ = done.send(write_saved(generation, &copy)); });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(result) = written.await else { return };
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(()) => this.sign_in.save_warned = false,
                Err(error) => {
                    crate::log_line(&format!("connect: a conta deste computador não foi guardada codigo={:?}", error.kind()));
                    if on_screen && !this.sign_in.save_warned {
                        this.sign_in.save_warned = true;
                        window.push_notification(Notification::warning(tr_shared("connect_saved_not_written", &[])), cx);
                    }
                }
            });
        }).detach();
    }

    /// O id desta instalação para o pedido que o leva. Sem gerador seguro o pedido não sai: a falha vai ao diário e
    /// volta como a frase da tela.
    fn sign_in_install_id(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<String, String> {
        if let Some(id) = self.sign_in.saved.as_ref().map(|s| s.install_id.clone()).filter(|id| !id.is_empty()) { return Ok(id); }
        match install_id_from(hangar_connect_client::crypto::random::<16>()) {
            Ok(id) => {
                let copy = id.clone();
                self.sign_in_save(|saved| saved.install_id = copy, true, window, cx);
                Ok(id)
            }
            Err(code) => {
                crate::log_line(&format!("connect: o id desta instalação não foi gerado codigo={code}"));
                Err(tr_shared("connect_error_secure_random", &[]))
            }
        }
    }

    /// Lê a conta guardada, uma vez por abertura do app.
    fn sign_in_load(&mut self) {
        if self.sign_in.saved.is_some() { return; }
        let (saved, unread) = starting_point(load_saved());
        if let Some(code) = unread {
            crate::log_line(&format!("connect: a conta guardada deste computador não foi lida codigo={code}"));
            self.sign_in.error = Some(tr_shared("connect_saved_unreadable", &[]));
        }
        self.sign_in.saved = Some(saved);
    }

    /// A conta guardada com a credencial deste computador, para ler as máquinas dela fora da tela de entrada.
    pub(super) fn sign_in_known(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<(Client, AccountSession, String)> {
        self.sign_in_load();
        let session = self.sign_in.saved.as_ref()?.account.as_ref()?.session.clone();
        session.device.as_ref()?;
        Some((self.sign_in_client().ok()?, session, self.sign_in_install_id(window, cx).ok()?))
    }

    /// Guarda a credencial deste app como a conferência a deixou.
    pub(super) fn sign_in_rechecked(&mut self, session: AccountSession, status: DeviceStatus, window: &mut Window, cx: &mut Context<Self>) {
        let Some(saved) = self.sign_in.saved.as_ref().and_then(|kept| kept.rechecked(session, status)) else { return };
        self.sign_in_save(|kept| *kept = saved, false, window, cx);
    }

    /// O código que quem libera confere.
    pub(super) fn sign_in_install_code(&self) -> Option<String> {
        self.sign_in.saved.as_ref().map(|s| s.install_id.as_str()).filter(|id| !id.is_empty()).map(install_code)
    }

    /// O cartão fechou com este app esperando a liberação: quem acompanha daí em diante é a leitura da conta.
    pub(super) fn sign_in_wait_closed(&mut self) {
        if matches!(self.sign_in.stage, Stage::Release { .. }) && !self.connection_dialog { self.sign_in_restart(None); }
    }

    /// Larga o que estava no meio (a porta do Google e o código digitado vão junto) e recomeça em `place`. Com o e-mail já
    /// provado, o primeiro acesso termina o que faltou.
    fn sign_in_restart(&mut self, place: Option<LinkPlace>) {
        let proven = self.sign_in.proven && place.is_none();
        let (saved, client) = (self.sign_in.saved.take(), self.sign_in.client.take());
        self.sign_in = SignIn { place, saved, client, proven, fresh: proven, seq: self.sign_in.seq + 1, ..SignIn::default() };
    }

    /// Recomeça sem o "Continuar" da conta nova: ninguém disse que era esta, e o app sai dela.
    fn sign_in_abandon(&mut self, place: Option<LinkPlace>, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.sign_in.stage, Stage::NewAccount { .. }) {
            self.sign_in_store(None, window, cx);
            self.account_left();
        }
        self.sign_in_restart(place);
    }

    /// A tela que pedia a conta saiu.
    pub(super) fn sign_in_leave(&mut self, place: LinkPlace, window: &mut Window, cx: &mut Context<Self>) {
        if self.sign_in.place == Some(place) { self.sign_in_abandon(None, window, cx); }
    }

    /// Os campos nascem na primeira vez que a entrada aparece.
    fn sign_in_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sign_in.form.is_some() { return; }
        let user = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("login_account_or_user_hint", &[])));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let email = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("login_your_email", &[])));
        let code = cx.new(|cx| InputState::new(window, cx));
        let subscriptions = [&user, &password, &email, &code].map(|input| cx.subscribe_in(input, window,
            |this: &mut Hangar, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.sign_in_press_enter(window, cx),
                // Os botões acendem quando o e-mail e o código ficam válidos.
                InputEvent::Change => cx.notify(),
                _ => {}
            }));
        self.sign_in.form = Some(Form { user, password, email, code, _subscriptions: subscriptions.into() });
    }

    /// Com a conta guardada, a entrada retoma de onde parou.
    fn sign_in_ensure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sign_in.place.is_some() { self.sign_in_abandon(None, window, cx); }
        self.sign_in_fields(window, cx);
        if std::mem::replace(&mut self.sign_in.resumed, true) { return; }
        self.sign_in_load();
        let Some(saved) = self.sign_in.saved.as_ref() else { return };
        let account = saved.account.clone();
        // Sem gerador agora, o pedido que precisar do id tenta de novo e diz na tela. Arquivo ilegível não é regravado aqui.
        if saved.install_id.is_empty() && self.sign_in.error.is_none() && let Ok(id) = install_id_from(hangar_connect_client::crypto::random::<16>()) {
            self.sign_in_save(|saved| saved.install_id = id, false, window, cx);
        }
        if let Some(account) = account {
            self.sign_in.busy = true;
            self.sign_in_check_device(account.session, window, cx);
        }
    }

    fn sign_in_check_device(&mut self, session: AccountSession, window: &mut Window, cx: &mut Context<Self>) {
        let install_id = self.sign_in_install_id(window, cx);
        let client = self.sign_in_client();
        let email = self.sign_in.saved.as_ref().and_then(|s| s.account.as_ref()).and_then(|account| account.email.clone());
        let proven = self.sign_in.proven;
        self.sign_in_spawn(window, cx, move |tx| async move { let _ = tx.send(check_device(client, session, install_id, proven, email).await).await; });
    }

    /// "Entrar com Google": o navegador faz a entrada e volta a uma porta deste computador.
    fn sign_in_google(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sign_in.busy || !matches!(self.sign_in.stage, Stage::Form) { return; }
        cx.notify();
        let client = match self.sign_in_client() {
            Ok(client) => client,
            Err(error) => { self.sign_in.error = Some(error); return; }
        };
        self.sign_in.error = None;
        let tx = self.sign_in_channel(window, cx);
        let browser = tx.clone();
        let task = self.runtime.spawn(async move {
            let result = super::google_login::sign_in(&client, move |url| { let _ = browser.try_send(Reply::OpenBrowser(url)); }).await;
            let _ = tx.send(result.transpose().map_or(Reply::NoGoogle, |result| Reply::Proven(result, None))).await;
        });
        self.sign_in.stage = Stage::Google { _port: LoginPort(task) };
    }

    /// "Continuar" com o e-mail, e "Reenviar código".
    fn sign_in_send_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sign_in.busy { return; }
        let email = match (&self.sign_in.stage, self.sign_in.form.as_ref()) {
            (Stage::Form, Some(form)) => normalize_name(&form.email.read(cx).value()),
            (Stage::LoginCode { email, .. }, _) => email.clone(),
            _ => return,
        };
        cx.notify();
        if !looks_like_email(&email) {
            self.sign_in.error = Some(tr_shared("connect_email_invalid", &[]));
            return;
        }
        (self.sign_in.busy, self.sign_in.error) = (true, None);
        let client = self.sign_in_client();
        self.sign_in_spawn(window, cx, move |tx| async move {
            let result = match client { Err(error) => Err(error), Ok(client) => request_code(&client, &email).await };
            let _ = tx.send(Reply::CodeSent(email, result)).await;
        });
    }

    fn sign_in_confirm_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sign_in.busy { return; }
        let (Stage::LoginCode { request_id, email }, Some(form)) = (&self.sign_in.stage, self.sign_in.form.as_ref()) else { return };
        let Some(code) = email_code(&form.code.read(cx).value()) else { return };
        let (request_id, email) = (request_id.clone(), email.clone());
        (self.sign_in.busy, self.sign_in.error) = (true, None);
        let client = self.sign_in_client();
        self.sign_in_spawn(window, cx, move |tx| async move {
            let result = match client {
                Err(error) => Err(error),
                Ok(client) => client.confirm_login_code(CONNECT_SERVICE_URL, &request_id, &email, &code).await.map_err(|error| failure_text(&error, false)),
            };
            let _ = tx.send(Reply::Proven(result, Some(email))).await;
        });
        cx.notify();
    }

    /// Abre a entrada pela senha, com o e-mail já no campo; `error` diz por que não foi o código. Fora do primeiro acesso é o
    /// formulário de senha daquela tela.
    fn sign_in_by_password(&mut self, email: String, error: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(place) = self.sign_in.place {
            self.sign_in_restart(Some(place));
            match place {
                LinkPlace::Page => self.connect_by_password(error),
                LinkPlace::Setup => if let Some(wizard) = self.sign_in_wizard() { wizard.update(cx, |wizard, cx| wizard.link_by_password(error, cx)); },
            }
            return cx.notify();
        }
        (self.sign_in.stage, self.sign_in.others, self.sign_in.creating, self.sign_in.error) = (Stage::Form, true, false, error);
        let Some(form) = self.sign_in.form.as_ref() else { return };
        form.user.update(cx, |input, cx| input.set_value(email, window, cx));
        form.password.update(cx, |input, cx| input.focus(window, cx));
    }

    fn sign_in_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sign_in.busy || !matches!(self.sign_in.stage, Stage::Form) { return; }
        let Some(form) = self.sign_in.form.as_ref() else { return };
        let (name, password) = (form.user.read(cx).value().trim().to_string(), form.password.read(cx).value().to_string());
        let email = form.email.read(cx).value().trim().to_string();
        let creating = self.sign_in.creating;
        if name.is_empty() || password.is_empty() {
            self.sign_in.error = Some(tr_shared("login_fields_required", &[]));
            cx.notify();
            return;
        }
        if creating && !looks_like_email(&email) {
            self.sign_in.error = Some(tr_shared("connect_email_invalid", &[]));
            cx.notify();
            return;
        }
        // A senha sai do campo assim que o pedido parte.
        form.password.update(cx, |state, cx| state.set_value("", window, cx));
        (self.sign_in.busy, self.sign_in.error) = (true, None);
        self.sign_in.signup = creating.then(|| (email.clone(), password.clone()));
        let client = self.sign_in_client();
        self.sign_in_spawn(window, cx, move |tx| async move {
            let user = normalize_name(&name);
            let result = match client {
                Err(error) => Err(error),
                Ok(client) if creating => client.sign_up(CONNECT_SERVICE_URL, &user, &password, Some(&email)).await.map(SignInResult::Account)
                    .map_err(|error| failure_text(&error, true)),
                Ok(client) => client.sign_in_anywhere(CONNECT_SERVICE_URL, &user, &password).await.map_err(|error| failure_text(&error, false)),
            };
            let _ = tx.send(Reply::Signed(result, user)).await;
        });
        cx.notify();
    }

    fn sign_in_press_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.sign_in.stage {
            Stage::Form if self.sign_in.others => self.sign_in_submit(window, cx),
            Stage::Form => self.sign_in_send_code(window, cx),
            Stage::LoginCode { .. } => self.sign_in_confirm_code(window, cx),
            Stage::ConfirmEmail { .. } => self.sign_in_confirm_email(window, cx),
            Stage::Reset { sent: None, .. } => self.sign_in_reset_send(window, cx),
            Stage::Reset { sent: Some(_), .. } => self.sign_in_reset_confirm(window, cx),
            _ => {}
        }
    }

    /// O código e a senha não passam de uma etapa para a outra.
    fn sign_in_clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.sign_in.form.as_ref() else { return };
        for input in [&form.code, &form.password] { input.update(cx, |state, cx| state.set_value("", window, cx)); }
    }

    /// Entrou na conta (Google, código, senha, conta nova ou senha recuperada): guarda e confere este computador. A conta nova passa
    /// antes pela etapa do código do e-mail.
    fn sign_in_account(&mut self, session: AccountSession, name: String, email: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        // A credencial deste computador na mesma conta é reaproveitada: registrar outra pediria a liberação de novo.
        let device = self.sign_in.saved.as_ref().and_then(|s| s.device_for(&name, &session.service_url));
        let session = AccountSession { device, ..session };
        self.sign_in_store(Some(SavedAccount { name: name.clone(), email, session: session.clone() }), window, cx);
        // O que estava em voo era da conta de antes: um 401 dela apagaria esta.
        self.account_left();
        self.sign_in.fresh = true;
        match self.sign_in.signup.take() {
            Some((email, password)) => {
                self.sign_in_clear(window, cx);
                self.sign_in.busy = false;
                self.sign_in.stage = Stage::ConfirmEmail { name, session, email, password };
            }
            None => self.sign_in_check_device(session, window, cx),
        }
    }

    fn sign_in_confirm_email(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sign_in.busy { return; }
        let (Stage::ConfirmEmail { name, .. }, Some(form)) = (&self.sign_in.stage, self.sign_in.form.as_ref()) else { return };
        let Some(code) = email_code(&form.code.read(cx).value()) else { return };
        let name = name.clone();
        (self.sign_in.busy, self.sign_in.error) = (true, None);
        let client = self.sign_in_client();
        self.sign_in_spawn(window, cx, move |tx| async move {
            let result = match client {
                Err(error) => Err(error),
                Ok(client) => client.confirm_email(CONNECT_SERVICE_URL, &name, &code).await.map_err(|error| email_failure(&error)),
            };
            let _ = tx.send(Reply::EmailCode { resent: false, result }).await;
        });
        cx.notify();
    }

    /// Reenviar é pedir o mesmo e-mail de novo, e isso pede a senha: a digitada na criação, guardada só nesta etapa.
    fn sign_in_resend_email(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sign_in.busy { return; }
        let Stage::ConfirmEmail { name, email, password, .. } = &self.sign_in.stage else { return };
        let (name, email, password) = (name.clone(), email.clone(), password.clone());
        (self.sign_in.busy, self.sign_in.error) = (true, None);
        let client = self.sign_in_client();
        self.sign_in_spawn(window, cx, move |tx| async move {
            let result = match client {
                Err(error) => Err(error),
                Ok(client) => client.change_email(CONNECT_SERVICE_URL, &name, &password, &email).await.map_err(|error| change_email_failure(&error)),
            };
            let _ = tx.send(Reply::EmailCode { resent: true, result }).await;
        });
        cx.notify();
    }

    /// Confirmado ou "Depois": a conta funciona sem e-mail confirmado, e a entrada segue como seguiria.
    fn sign_in_email_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match std::mem::take(&mut self.sign_in.stage) {
            Stage::ConfirmEmail { session, .. } => {
                (self.sign_in.busy, self.sign_in.error) = (true, None);
                self.sign_in_clear(window, cx);
                self.sign_in_check_device(session, window, cx);
            }
            other => self.sign_in.stage = other,
        }
        cx.notify();
    }

    /// `open`: "Esqueci a senha" abre a recuperação; sem ele, volta ao formulário.
    fn sign_in_reset_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.sign_in.seq += 1;
        self.sign_in.stage = if open { Stage::Reset { sent: None, guest: false } } else { Stage::Form };
        (self.sign_in.busy, self.sign_in.error) = (false, None);
        self.sign_in_clear(window, cx);
        cx.notify();
    }

    /// Enviar e reenviar o código. O nome é procurado antes: convidado ouve "peça ao dono" e nada sai.
    fn sign_in_reset_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sign_in.busy { return; }
        let (Stage::Reset { sent, .. }, Some(form)) = (&self.sign_in.stage, self.sign_in.form.as_ref()) else { return };
        // O nome vai ao serviço como no login; num e-mail só muda a caixa.
        let login = sent.clone().unwrap_or_else(|| normalize_name(&form.user.read(cx).value()));
        if login.is_empty() { return; }
        (self.sign_in.busy, self.sign_in.error) = (true, None);
        let client = self.sign_in_client();
        self.sign_in_spawn(window, cx, move |tx| async move {
            let result = match client { Err(error) => Err(error), Ok(client) => reset_request(&client, &login).await };
            let _ = tx.send(Reply::ResetSent(login, result)).await;
        });
        cx.notify();
    }

    fn sign_in_reset_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sign_in.busy { return; }
        let (Stage::Reset { sent: Some(login), .. }, Some(form)) = (&self.sign_in.stage, self.sign_in.form.as_ref()) else { return };
        let (Some(code), password) = (email_code(&form.code.read(cx).value()), form.password.read(cx).value().to_string()) else { return };
        if password.is_empty() { return; }
        let login = login.clone();
        form.password.update(cx, |state, cx| state.set_value("", window, cx));
        (self.sign_in.busy, self.sign_in.error) = (true, None);
        let client = self.sign_in_client();
        self.sign_in_spawn(window, cx, move |tx| async move {
            let result = match client {
                Err(error) => Err(error),
                Ok(client) => client.confirm_password_reset(CONNECT_SERVICE_URL, &login, &code, &password).await
                    .map_err(|error| email_failure(&error)),
            };
            let _ = tx.send(Reply::ResetDone(result)).await;
        });
        cx.notify();
    }

    /// Sair: a conta sai do disco (o id desta instalação e a credencial deste computador ficam) e a entrada volta ao
    /// formulário.
    fn sign_in_sign_out(&mut self, notice: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.sign_in.stage, Stage::Guest { .. }) { self.sign_in_store(None, window, cx); }
        self.sign_in.seq += 1;
        (self.sign_in.stage, self.sign_in.busy, self.sign_in.error) = (Stage::Form, false, notice);
        (self.sign_in.signup, self.sign_in.proven, self.sign_in.created, self.sign_in.fresh) = (None, false, false, false);
        self.account_left();
        cx.notify();
    }

    /// "Sair" deste app em Servidores: a conta guardada também sai, senão os computadores dela voltariam.
    pub(super) fn sign_in_forget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sign_in_load();
        self.account.exits += 1;
        if self.sign_in.saved.as_ref().is_some_and(|saved| saved.account.is_some()) { self.sign_in_sign_out(None, window, cx); }
        // Sem conta guardada, os pedidos em voo são os do servidor de que se saiu.
        else { self.account_left(); }
    }

    /// O serviço não aceita mais a sessão guardada. Fora da tela de entrada ela sai calada: o app segue pelo servidor.
    pub(super) fn sign_in_ended(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sign_in.entered() { return self.sign_in_sign_out(Some(tr_shared("connect_session_ended", &[])), window, cx); }
        self.sign_in_store(None, window, cx);
        self.account_left();
    }

    fn sign_in_toggle(&mut self, id: String, on: bool, cx: &mut Context<Self>) {
        let Stage::Guest { picked, .. } = &mut self.sign_in.stage else { return };
        picked.retain(|p| *p != id);
        if on { picked.push(id); }
        cx.notify();
    }

    fn sign_in_enter_guest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Stage::Guest { servers: list, picked, .. } = &self.sign_in.stage else { return };
        let base = super::servers::new_id();
        let entries: Vec<ServerEntry> = list.iter().filter(|s| picked.contains(&s.id)).enumerate()
            .map(|(n, server)| server_entry(format!("{base}{n}"), server.label.clone(), server.base_url.clone(), server.token.clone())).collect();
        let Some(first) = entries.first().cloned() else { return };
        self.merge_servers(entries, cx);
        self.sign_in_finish(first, window, cx);
    }

    /// A lista da conta chegou com "Você entrou" na tela, antes de os outros computadores entrarem: o Hangar deste entra pelo
    /// endereço daqui e, na entrada de agora, é ligado à conta.
    pub(super) fn sign_in_list_read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(computer) = self.account.this.clone() else { return };
        if let Some((address, token)) = computer.found && !self.servers.iter().any(|entry| super::servers::is_this_computer(&entry.address)) {
            self.merge_servers(vec![server_entry(super::servers::new_id(), super::servers::default_label(&address), address, token)], cx);
        }
        let empty = matches!(&self.account.list, Some(Ok(list)) if list.is_empty());
        let created = self.sign_in.created;
        let Stage::Entered { hold, note, .. } = &mut self.sign_in.stage else { return };
        if !self.sign_in.fresh && !*hold { return; }
        *hold = created && empty;
        if *hold { return; }
        if computer.read {
            *note = None;
            self.sign_in.fresh = false;
            return self.sign_in_link_this(window, cx);
        }
        if computer.api.is_none() && !computer.unreachable { return; }
        self.sign_in.unread += 1;
        if self.sign_in.unread == UNREAD_LIMIT { *note = Some(here_unreachable()); }
    }

    /// O pedido de ligar o servidor de `api` à conta, comum às telas; `done` recebe a resposta.
    fn sign_in_link(&mut self, api: Api, name: &str, account: SavedAccount, window: &mut Window, cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<Value, Failure>, &mut Window, &mut Context<Self>) + 'static) {
        let here = api.is_loopback();
        let known = self.account.this.as_ref().filter(|_| here).and_then(|this| this.id.as_deref());
        let base = link_name(known.unwrap_or(name));
        if here { self.account.linking = Some(base.clone()); }
        let (tx, rx) = futures::channel::oneshot::channel();
        let (named, name) = futures::channel::oneshot::channel();
        self.runtime.spawn(async move { let _ = tx.send(link_this_computer(&api, &account.name, &account.session.token, &base, named).await); });
        cx.spawn_in(window, async move |this, cx| {
            if here && let Ok(name) = name.await { let _ = this.update(cx, |this, _| this.account.linking = Some(name)); }
            let result = rx.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update_in(cx, |this, window, cx| {
                if here {
                    this.account.linking = None;
                    if let (Ok(status), Some(computer)) = (&result, this.account.this.as_mut()) { computer.host = status["host"].as_str().map(str::to_owned); }
                }
                done(this, result, window, cx);
                this.read_connect_account(window, cx);
                cx.notify();
            });
        }).detach();
    }

    /// Liga o Hangar deste computador à conta. Já ligado a outra, ele continua nela.
    fn sign_in_link_this(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(computer), Some(account)) = (self.account.this.clone(), self.sign_in.saved.as_ref().and_then(|s| s.account.clone())) else { return };
        // Sem o estado dele não se sabe se já está em outra conta.
        if !computer.read && (computer.api.is_some() || computer.unreachable) { return self.sign_in_note(here_unreachable(), window, cx); }
        let Some(api) = computer.api else { return };
        if let Some(host) = &computer.host {
            if split_host(host).is_some_and(|(_, owner)| owner != account.name) { self.sign_in_note(tr_shared("connect_link_other_account", &[]), window, cx); }
            return;
        }
        if !computer.link_session { return self.sign_in_note(tr_shared("connect_link_needs_update", &[]), window, cx); }
        let name = super::invite::computer_name().unwrap_or_default();
        self.sign_in_link(api, &name, account, window, cx, |this, result, window, cx| match result {
            Ok(status) if status["host"].is_string() => {}
            Ok(_) => this.sign_in_note(tr("invalid_response"), window, cx),
            Err(error) => this.sign_in_note(super::connect::failure_text(&error), window, cx),
        });
    }

    fn sign_in_wizard(&self) -> Option<Entity<setup::SetupWizard>> { self.setup.clone().or_else(|| self.setup_hidden.clone()) }

    /// E-mail provado na página do Connect ou no assistente: o servidor daquela tela entra na conta, com as etapas dela, e os
    /// outros computadores entram no app.
    fn sign_in_link_place(&mut self, place: LinkPlace, window: &mut Window, cx: &mut Context<Self>) {
        let Some(account) = self.sign_in.saved.as_ref().and_then(|s| s.account.clone()) else { return };
        self.sign_in_restart(None);
        self.account_left();
        let wizard = self.sign_in_wizard();
        let api = match place {
            LinkPlace::Page => self.connect_link_started(),
            LinkPlace::Setup => wizard.as_ref().and_then(|wizard| wizard.update(cx, |wizard, cx| wizard.link_started(cx))),
        };
        // A resposta é do assistente que pediu: fechado, ela não vai para o que abriu depois.
        let wizard = wizard.map(|wizard| wizard.downgrade());
        let Some(api) = api else { return self.read_connect_account(window, cx) };
        let name = if api.is_loopback() { super::invite::computer_name().unwrap_or_default() } else { self.vault_machine_label(&self.active_key(), cx) };
        let saved = self.connect_send_later();
        self.sign_in_link(api, &name, account, window, cx, move |this, result, window, cx| match place {
            LinkPlace::Page => { this.runtime.spawn(saved(ConnectReply::Saved(result))); }
            LinkPlace::Setup => if let Some(wizard) = &wizard {
                let _ = wizard.update(cx, |wizard, cx| wizard.linked(result, false, window, cx));
            },
        });
        // Os outros computadores não esperam a ligação deste.
        self.read_connect_account(window, cx);
    }

    /// Por que este computador não entrou na conta; com a tela já fechada, num aviso.
    fn sign_in_note(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.sign_in.stage {
            Stage::Entered { note, .. } => *note = Some(text),
            _ => window.push_notification(Notification::warning(text), cx),
        }
    }

    /// O que abre ao continuar: o Hangar deste computador ou, sem ele, o primeiro que entrou.
    fn sign_in_first(&self) -> Option<ServerEntry> {
        let usable = || self.servers.iter().filter(|s| super::servers::has_section(s) && !s.invite);
        usable().find(|s| super::servers::is_this_computer(&s.address)).or_else(|| usable().next()).cloned()
    }

    fn sign_in_continue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(first) = self.sign_in_first() else { return };
        // Continuar é dizer que a conta nova é esta mesma; e quem ainda não respondeu tem a última chance.
        let link = self.sign_in.fresh || matches!(self.sign_in.stage, Stage::Entered { hold: true, .. });
        self.sign_in_finish(first, window, cx);
        // Depois de a tela fechar: o motivo de não ligar sai num aviso.
        if link { self.sign_in_link_this(window, cx); }
    }

    /// A entrada some e a máquina abre; as que ainda faltam seguem entrando pelo `AccountWatch`.
    fn sign_in_finish(&mut self, first: ServerEntry, window: &mut Window, cx: &mut Context<Self>) {
        let (saved, form, client) = (self.sign_in.saved.take(), self.sign_in.form.take(), self.sign_in.client.take());
        self.sign_in = SignIn { saved, form, client, resumed: true, seq: self.sign_in.seq + 1, ..SignIn::default() };
        self.activate_server(first, window, cx);
    }

    fn sign_in_reply(&mut self, seq: u64, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        if seq != self.sign_in.seq { return; }
        match reply {
            Reply::Signed(Err(error), _) => (self.sign_in.busy, self.sign_in.error, self.sign_in.signup) = (false, Some(error), None),
            Reply::Signed(Ok(SignInResult::Guest { servers, .. }), user) => {
                let picked = servers.iter().map(|s| s.id.clone()).collect();
                (self.sign_in.busy, self.sign_in.stage) = (false, Stage::Guest { user, servers, picked });
            }
            Reply::Signed(Ok(SignInResult::Account(session)), typed) => {
                let email = self.sign_in.signup.as_ref().map(|(email, _)| email.clone()).or_else(|| looks_like_email(&typed).then(|| typed.clone()));
                let name = session.name.clone().unwrap_or(typed);
                self.sign_in_account(session, name, email, window, cx);
            }
            Reply::OpenBrowser(url) => cx.open_url(&url),
            Reply::CodeSent(email, result) => {
                self.sign_in.busy = false;
                match result {
                    Err(error) => self.sign_in.error = Some(error),
                    // A senha da convidada não liga computador nenhum.
                    Ok(CodeRequest::Guest) if self.sign_in.place.is_some() => self.sign_in.error = Some(tr_shared("connect_link_guest_email", &[])),
                    Ok(CodeRequest::Guest) => self.sign_in_by_password(email, Some(tr_shared("login_guest_needs_password", &[])), window, cx),
                    Ok(CodeRequest::Password) => {
                        let why = self.sign_in.place.map(|_| tr_shared("login_password_only", &[]));
                        self.sign_in_by_password(email, why, window, cx);
                    }
                    Ok(CodeRequest::Sent(request_id)) => {
                        if matches!(self.sign_in.stage, Stage::LoginCode { .. }) {
                            window.push_notification(Notification::info(tr_shared("login_code_sent", &[("email", &email)])), cx);
                        }
                        self.sign_in.stage = Stage::LoginCode { request_id, email };
                        if let Some(form) = self.sign_in.form.as_ref() {
                            form.code.update(cx, |input, cx| { input.set_value("", window, cx); input.focus(window, cx); });
                        }
                    }
                }
            }
            Reply::Proven(result, email) => {
                if matches!(self.sign_in.stage, Stage::Google { .. }) {
                    self.sign_in.stage = Stage::Form;
                    window.activate_window();
                }
                match result {
                    Err(error) => (self.sign_in.busy, self.sign_in.error) = (false, Some(error)),
                    Ok(SignedIn { session, created }) => {
                        (self.sign_in.busy, self.sign_in.proven, self.sign_in.created) = (true, true, created);
                        self.sign_in_clear(window, cx);
                        let name = session.name.clone().unwrap_or_default();
                        self.sign_in_account(session, name, email, window, cx);
                    }
                }
            }
            Reply::NoGoogle => {
                self.sign_in.stage = Stage::Form;
                self.sign_in_by_password(String::new(), Some(tr_shared("login_password_only", &[])), window, cx);
            }
            Reply::EmailCode { resent, result } => {
                self.sign_in.busy = false;
                match result {
                    Err(error) => self.sign_in.error = Some(error),
                    Ok(()) if resent => if let Stage::ConfirmEmail { email, .. } = &self.sign_in.stage {
                        window.push_notification(Notification::info(tr_shared("connect_email_code_hint", &[("email", email)])), cx);
                    },
                    Ok(()) => {
                        window.push_notification(Notification::success(tr_shared("connect_email_confirmed", &[])), cx);
                        self.sign_in_email_done(window, cx);
                    }
                }
            }
            Reply::ResetSent(login, result) => {
                self.sign_in.busy = false;
                match result {
                    Err(error) => self.sign_in.error = Some(error),
                    Ok(sent) => if let Stage::Reset { sent: at, guest } = &mut self.sign_in.stage { (*at, *guest) = (sent.then_some(login), !sent); },
                }
            }
            Reply::ResetDone(Err(error)) => (self.sign_in.busy, self.sign_in.error) = (false, Some(error)),
            Reply::ResetDone(Ok((session, name))) => {
                window.push_notification(Notification::success(tr_shared("connect_reset_done", &[])), cx);
                self.sign_in.stage = Stage::Form;
                self.sign_in_clear(window, cx);
                self.sign_in_account(session, name, None, window, cx);
            }
            Reply::Device(Err(error)) => {
                self.sign_in.busy = false;
                // Na espera a falha de uma releitura não tira a tela; a próxima tenta de novo.
                if matches!(self.sign_in.stage, Stage::Release { .. }) { self.sign_in_recheck(window, cx); } else {
                    self.sign_in.proven = false;
                    // O código já foi gasto: a entrada recomeça pelo formulário.
                    if matches!(self.sign_in.stage, Stage::LoginCode { .. }) { self.sign_in.stage = Stage::Form; }
                    self.sign_in.error = Some(error);
                }
            }
            Reply::Device(Ok((session, status, email))) => {
                (self.sign_in.busy, self.sign_in.proven) = (false, false);
                let name = self.sign_in.saved.as_ref().and_then(|s| s.account.as_ref()).map(|a| a.name.clone()).unwrap_or_default();
                let account = SavedAccount { name, email, session: session.clone() };
                let label = account.label();
                self.sign_in_save(|saved| saved.answered(account, status), true, window, cx);
                // Liga mesmo esperando liberação: quem liga é a sessão, e a espera é só deste app.
                if let Some(place) = self.sign_in.place {
                    if self.sign_in.created { self.sign_in.stage = Stage::NewAccount { label }; } else { self.sign_in_link_place(place, window, cx); }
                    return cx.notify();
                }
                if status == DeviceStatus::Approved {
                    self.sign_in.others = false;
                    self.sign_in.stage = Stage::Entered { label, hold: false, note: None };
                    self.account_left();
                    self.read_connect_account(window, cx);
                } else {
                    let revoked = status == DeviceStatus::Revoked;
                    self.sign_in.stage = Stage::Release { label, session, revoked };
                    if !revoked { self.sign_in_recheck(window, cx); }
                }
            }
            Reply::Ended => self.sign_in_sign_out(Some(tr_shared("connect_session_ended", &[])), window, cx),
        }
        cx.notify();
    }

    /// Grava na lista a máquina que acabou de dar uma credencial a este app.
    pub(super) fn keep_entered(&mut self, entry: MachineEntry, machine_id: Option<String>, cx: &mut Context<Self>) -> ServerEntry {
        let connect = machine_id.map(|id| api::route::ConnectRoute {
            url: entry.base_url.trim_end_matches('/').to_owned(), id, device_id: entry.device_id.clone(), token: entry.token.clone() });
        self.merge_connected(server_entry(super::servers::new_id(), entry.label, entry.base_url, entry.token), connect, cx)
    }

    fn sign_in_recheck(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seq = self.sign_in.seq;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(RECHECK).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.sign_in.seq != seq || !this.connection_dialog { return; }
                if let Stage::Release { session, revoked: false, .. } = &this.sign_in.stage {
                    let session = session.clone();
                    this.sign_in_check_device(session, window, cx);
                }
            });
        }).detach();
    }

    /// Pedir de novo depois de a conta tirar o acesso: a credencial antiga sai e nasce outro pedido.
    fn sign_in_request_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Stage::Release { session, .. } = &self.sign_in.stage else { return };
        let session = AccountSession { device: None, ..session.clone() };
        // O pedido novo leva o id; sem ele a espera ignoraria a falha, então ela fica na tela aqui.
        if let Err(error) = self.sign_in_install_id(window, cx) {
            self.sign_in.error = Some(error);
            cx.notify();
            return;
        }
        self.sign_in.busy = true;
        self.sign_in_check_device(session, window, cx);
        cx.notify();
    }

    /// `tag`: o selo da convidada antes do nome.
    fn render_account_top(tag: Option<String>, label: String, cx: &mut Context<Self>) -> Div {
        account_top(tag, label, sign_out_button("sign-in-out").on_click(cx.listener(|this, _, window, cx| this.sign_in_sign_out(None, window, cx))))
    }

    fn render_pick_row(id: String, title: String, subtitle: String, on: bool, cx: &mut Context<Self>) -> Div {
        let check = pick_checkbox(&format!("sign-in-pick-{id}"), title.clone(), on, true)
            .on_click(cx.listener(move |this, on: &bool, _, cx| this.sign_in_toggle(id.clone(), *on, cx)));
        pick_row(title, subtitle, None, check)
    }

    /// A conta acabou de nascer, e a pessoa pode ter outra.
    fn render_other_account(cx: &mut Context<Self>) -> Div {
        div().flex().justify_center().child(Button::new("sign-in-other-account").ghost().small().text_color(theme::accent_text())
            .label(tr_shared("connect_entered_other_account", &[])).on_click(cx.listener(|this, _, window, cx| {
                this.sign_in_sign_out(None, window, cx);
                this.sign_in_by_password(String::new(), None, window, cx);
                cx.notify();
            })))
    }

    /// Google, o e-mail e o código dele: a mesma peça no primeiro acesso, na página do Connect e no assistente.
    fn render_sign_in_steps(&self, card: Div, cx: &mut Context<Self>) -> Div {
        let busy = self.sign_in.busy;
        match &self.sign_in.stage {
            Stage::Google { .. } => card.items_center()
                .child(div().pt_2().child(img(google_logo()).size(px(56.))))
                .child(div().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD).child(tr_shared("login_google", &[])))
                .child(div().id("sign-in-google-wait").role(Role::Status).text_center().child(muted(tr_shared("login_google_waiting", &[]))))
                .child(Button::new("sign-in-google-cancel").ghost().small().label(tr_shared("comum_cancelar", &[]))
                    .on_click(cx.listener(|this, _, window, cx| this.sign_in_reset_open(false, window, cx)))),
            Stage::LoginCode { email, .. } => {
                let Some(form) = self.sign_in.form.as_ref() else { return card };
                let ready = email_code(&form.code.read(cx).value()).is_some();
                card.child(div().text_center().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD).child(tr_shared("login_code_title", &[])))
                    .child(div().text_center().child(muted(tr_shared("login_code_sent", &[("email", email)]))))
                    .child(Input::new(&form.code).h(px(46.)).disabled(busy).aria_label(tr_shared("connect_email_code", &[])))
                    .when_some(self.sign_in.error.clone(), |el, error| el.child(alert(error)))
                    .child(Button::new("sign-in-code-confirm").primary().w_full().h(px(46.)).loading(busy).disabled(busy || !ready).label(tr_shared("login_continue", &[]))
                        .on_click(cx.listener(|this, _, window, cx| this.sign_in_confirm_code(window, cx))))
                    .child(div().flex().justify_center().gap_2()
                        .child(Button::new("sign-in-code-resend").ghost().small().disabled(busy).label(tr_shared("connect_email_resend", &[]))
                            .on_click(cx.listener(|this, _, window, cx| this.sign_in_send_code(window, cx))))
                        .child(Button::new("sign-in-code-other").ghost().small().disabled(busy).label(tr_shared("login_other_email", &[]))
                            .on_click(cx.listener(|this, _, window, cx| this.sign_in_reset_open(false, window, cx)))))
            }
            Stage::NewAccount { label } => card
                .child(div().text_center().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD).child(tr_shared("connect_entered_title", &[])))
                .child(div().text_center().child(muted(tr_shared("connect_signed_in_as", &[("name", label)]))))
                .child(div().text_center().child(muted(tr_shared("connect_entered_empty", &[]))))
                .child(Button::new("sign-in-new-account").primary().w_full().h(px(46.)).label(tr_shared("login_continue", &[]))
                    .on_click(cx.listener(|this, _, window, cx| if let Some(place) = this.sign_in.place { this.sign_in_link_place(place, window, cx); cx.notify(); })))
                .child(Self::render_other_account(cx)),
            _ => {
                let Some(form) = self.sign_in.form.as_ref() else { return card };
                let ready = looks_like_email(&form.email.read(cx).value());
                let line = || div().flex_1().h(px(1.)).bg(theme::border());
                card.child(google_button("sign-in-google", cx).disabled(busy).on_click(cx.listener(|this, _, window, cx| this.sign_in_google(window, cx))))
                    .child(div().flex().items_center().gap_3().text_sm().text_color(theme::muted()).child(line()).child(tr_shared("login_or", &[])).child(line()))
                    .child(Input::new(&form.email).h(px(46.)).disabled(busy).aria_label(tr_shared("login_your_email", &[])))
                    .when_some(self.sign_in.error.clone(), |el, error| el.child(alert(error)))
                    .child(Button::new("sign-in-continue").w_full().h(px(46.)).loading(busy).disabled(busy || !ready).label(tr_shared("login_continue", &[]))
                        .on_click(cx.listener(|this, _, window, cx| this.sign_in_send_code(window, cx))))
            }
        }
    }

    /// A entrada nas telas que ligam um servidor à conta; "Entrar com senha" abre o formulário delas.
    pub(super) fn render_link_entry(&mut self, place: LinkPlace, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.sign_in.place != Some(place) { self.sign_in_abandon(Some(place), window, cx); }
        self.sign_in_fields(window, cx);
        self.sign_in_load();
        let entry = self.render_sign_in_steps(sign_in_card(), cx);
        if !matches!(self.sign_in.stage, Stage::Form) { return entry; }
        entry.child(div().flex().justify_center().child(Button::new("sign-in-password").ghost().small().text_color(theme::accent_text())
            .disabled(self.sign_in.busy).label(tr_shared("login_with_password", &[]))
            .on_click(cx.listener(|this, _, window, cx| this.sign_in_by_password(String::new(), None, window, cx)))))
    }

    /// O alto do cartão de conexão na entrada pelo Connect: o formulário, a espera da liberação ou "Você entrou".
    pub(super) fn render_first_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.sign_in_ensure(window, cx);
        let busy = self.sign_in.busy;
        let card = sign_in_card();
        let field = |label: String, input: &Entity<InputState>| form_field(label.clone(), Input::new(input).disabled(busy).aria_label(label));
        match &self.sign_in.stage {
            Stage::Form if !self.sign_in.others => self.render_sign_in_steps(card.px(px(32.)).child(form_heading("sign-in-mark", busy, cx.reduce_motion())), cx),
            Stage::Google { .. } | Stage::LoginCode { .. } | Stage::NewAccount { .. } => self.render_sign_in_steps(card.px(px(32.)), cx),
            Stage::Form => {
                let Some(form) = self.sign_in.form.as_ref() else { return card };
                let creating = self.sign_in.creating;
                let email_ok = looks_like_email(&form.email.read(cx).value());
                card.child(form_heading("sign-in-mark", busy, cx.reduce_motion()))
                    .child(field(tr_shared(if creating { "connect_account_name" } else { "login_account_or_user" }, &[]), &form.user))
                    .when(creating, |el| el.child(field(tr_shared("connect_email", &[]), &form.email)))
                    .child(field(tr("login_senha"), &form.password))
                    .when(creating, |el| el.child(muted(tr_shared("connect_account_rules", &[]))))
                    .when_some(self.sign_in.error.clone(), |el, error| el.child(alert(error)))
                    .child(submit_button("sign-in-go", creating, busy).disabled(busy || creating && !email_ok)
                        .on_click(cx.listener(|this, _, window, cx| this.sign_in_submit(window, cx))))
                    .child(div().flex().justify_center().gap_2()
                        .when(!creating, |el| el.child(Button::new("sign-in-forgot").ghost().small().disabled(busy)
                            .label(tr_shared("connect_forgot_password", &[]))
                            .on_click(cx.listener(|this, _, window, cx| this.sign_in_reset_open(true, window, cx)))))
                        .child(Button::new("sign-in-mode").ghost().small().disabled(busy)
                            .label(tr_shared(if creating { "connect_have_account" } else { "connect_create_free" }, &[]))
                            .on_click(cx.listener(|this, _, window, cx| {
                                (this.sign_in.creating, this.sign_in.error) = (!this.sign_in.creating, None);
                                let hint = if this.sign_in.creating { String::new() } else { tr_shared("login_account_or_user_hint", &[]) };
                                if let Some(form) = this.sign_in.form.as_ref() {
                                    form.user.update(cx, |input, cx| input.set_placeholder(hint, window, cx));
                                }
                                cx.notify();
                            }))))
            }
            Stage::ConfirmEmail { name, email, .. } => {
                let Some(form) = self.sign_in.form.as_ref() else { return card };
                let code_ok = email_code(&form.code.read(cx).value()).is_some();
                card.child(Self::render_account_top(None, tr_shared("connect_signed_in_as", &[("name", name)]), cx))
                    .child(section_heading(tr_shared("connect_email_code_title", &[])))
                    .child(muted(tr_shared("connect_email_code_hint", &[("email", email)])))
                    .child(field(tr_shared("connect_email_code", &[]), &form.code))
                    .when_some(self.sign_in.error.clone(), |el, error| el.child(alert(error)))
                    .child(Button::new("sign-in-email-confirm").primary().w_full().loading(busy).disabled(busy || !code_ok)
                        .label(tr_shared("comum_confirmar", &[]))
                        .on_click(cx.listener(|this, _, window, cx| this.sign_in_confirm_email(window, cx))))
                    .child(div().flex().justify_center().gap_2()
                        .child(Button::new("sign-in-email-resend").ghost().small().disabled(busy).label(tr_shared("connect_email_resend", &[]))
                            .on_click(cx.listener(|this, _, window, cx| this.sign_in_resend_email(window, cx))))
                        .child(Button::new("sign-in-email-later").ghost().small().disabled(busy).label(tr_shared("connect_email_later", &[]))
                            .on_click(cx.listener(|this, _, window, cx| this.sign_in_email_done(window, cx)))))
            }
            Stage::Reset { sent, guest } => {
                let Some(form) = self.sign_in.form.as_ref() else { return card };
                let login = tr_shared("connect_reset_login", &[]);
                let card = card.child(section_heading(tr_shared("connect_reset_title", &[])))
                    .child(form_field(login.clone(), Input::new(&form.user).disabled(busy || sent.is_some()).aria_label(login)))
                    .when(*guest, |el| el.child(div().id("sign-in-reset-guest").role(Role::Status).child(muted(tr_shared("connect_reset_guest", &[])))));
                let card = match sent {
                    None => card.when_some(self.sign_in.error.clone(), |el, error| el.child(alert(error)))
                        .child(Button::new("sign-in-reset-send").primary().w_full().loading(busy)
                            .disabled(busy || form.user.read(cx).value().trim().is_empty()).label(tr_shared("connect_reset_send", &[]))
                            .on_click(cx.listener(|this, _, window, cx| this.sign_in_reset_send(window, cx)))),
                    Some(_) => {
                        let ready = email_code(&form.code.read(cx).value()).is_some() && !form.password.read(cx).value().is_empty();
                        card.child(div().id("sign-in-reset-sent").role(Role::Status).child(muted(tr_shared("connect_reset_sent", &[]))))
                            .child(field(tr_shared("connect_email_code", &[]), &form.code))
                            .child(field(tr_shared("connect_reset_new_password", &[]), &form.password))
                            .child(muted(tr_shared("connect_account_rules", &[])))
                            .when_some(self.sign_in.error.clone(), |el, error| el.child(alert(error)))
                            .child(Button::new("sign-in-reset-confirm").primary().w_full().loading(busy).disabled(busy || !ready)
                                .label(tr_shared("login_entrar", &[]))
                                .on_click(cx.listener(|this, _, window, cx| this.sign_in_reset_confirm(window, cx))))                    }
                };
                card.child(div().flex().justify_center().child(Button::new("sign-in-reset-back").ghost().small().disabled(busy)
                    .label(tr_shared("comum_voltar", &[]))
                    .on_click(cx.listener(|this, _, window, cx| this.sign_in_reset_open(false, window, cx)))))
            }
            Stage::Release { label, revoked, .. } => {
                let code = self.sign_in_install_code();
                let wait = div().id("sign-in-release").role(Role::Status).flex().flex_col().gap(px(6.)).p_3().rounded(px(10.)).border_1()
                    .border_color(theme::warning()).bg(theme::warning().alpha(0.1)).text_sm().text_color(theme::warning()).whitespace_normal();
                let wait = if *revoked { wait.child(tr_shared("connect_device_revoked_notice", &[])) } else {
                    wait.child(div().font_weight(FontWeight::SEMIBOLD).child(tr_shared("connect_release_waiting", &[])))
                        .child(tr_shared("connect_release_body", &[]))
                };
                card.child(Self::render_account_top(None, tr_shared("connect_signed_in_as", &[("name", label)]), cx))
                    .child(section_heading(tr_shared("connect_release_title_desktop", &[])))
                    .child(wait)
                    .when(!*revoked, |el| match code {
                        Some(code) => el.child(div().text_sm().text_color(theme::muted()).text_center().child(tr_shared("connect_release_code", &[])))
                            .child(div().text_center().font_family(theme::MONO).text_size(px(22.)).child(code)),
                        None => el.child(muted(tr_shared("connect_install_code_no_random", &[]))),
                    })
                    .when(*revoked, |el| el.child(Button::new("sign-in-again").primary().w_full().loading(busy).disabled(busy)
                        .label(tr_shared("connect_device_request_again", &[]))
                        .on_click(cx.listener(|this, _, window, cx| this.sign_in_request_again(window, cx)))))
                    .when_some(self.sign_in.error.clone(), |el, error| el.child(alert(error)))
            }
            Stage::Entered { label, hold, note } => {
                let card = card.child(div().text_center().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD).child(tr_shared("connect_entered_title", &[])));
                let account = Self::render_account_top(None, tr_shared("connect_signed_in_as", &[("name", label)]), cx);
                let list = match &self.account.list {
                    None => return card.child(div().id("sign-in-machines-loading").role(Role::Status).text_center().child(muted(tr_shared("comum_carregando", &[]))))
                        .child(account),
                    Some(Err(error)) => return card.child(alert(error.clone()))
                        .child(Button::new("sign-in-machines-retry").outline().label(tr_shared("lista_tentar_novamente", &[]))
                            .on_click(cx.listener(|this, _, window, cx| this.read_connect_account(window, cx))))
                        .child(account),
                    Some(Ok(list)) => list,
                };
                let here = self.account.this.as_ref();
                let mut machines: Vec<(&ConnectMachine, Standing)> = list.iter().map(|machine| (machine, self.account_standing(machine))).collect();
                machines.sort_by_key(|(machine, standing)| (*standing != Standing::This, !machine.online));
                // O Hangar daqui aparece antes de entrar na conta, e fica quando não entra.
                let apart = here.is_some_and(|here| here.api.is_some()) && !machines.iter().any(|(_, standing)| *standing == Standing::This);
                let others = machines.iter().any(|(_, standing)| *standing != Standing::This);
                let all_in = machines.iter().all(|(_, standing)| matches!(standing, Standing::This | Standing::InApp));
                let text = tr_shared(if !others { "connect_entered_empty" } else if all_in { "connect_entered_subtitle" } else { "connect_computers_title" }, &[]);
                let hold = *hold;
                card.child(div().text_center().child(muted(text)))
                    .children(apart.then(|| entered_row("this", super::invite::computer_name().unwrap_or_else(|| tr("connect_computer_this")), standing_label(&Standing::This, true)
                        .map(IntoElement::into_any_element), None)))
                    .children(machines.into_iter().map(|(machine, standing)| {
                        let error = if let Standing::Failed(error) = &standing { Some(error.clone()) } else { None };
                        let right = standing_label(&standing, true).map(IntoElement::into_any_element).unwrap_or_else(|| {
                            let target = machine.clone();
                            Button::new(SharedString::from(format!("sign-in-add-{}", machine.machine_id))).outline().small().flex_shrink_0()
                                .label(tr_shared(if error.is_some() { "connect_retry" } else { "connect_row_add" }, &[]))
                                .on_click(cx.listener(move |this, _, window, cx| this.add_by_hand(target.clone(), None, window, cx))).into_any_element()
                        });
                        entered_row(&machine.machine_id, machine.name.clone(), Some(right), error)
                    }))
                    .when_some(note.clone(), |el, note| el.child(div().id("sign-in-note").role(Role::Status).child(muted(note))))
                    .child(Button::new("sign-in-done").primary().w_full().h(px(46.)).disabled(self.sign_in_first().is_none()).label(tr_shared("login_continue", &[]))
                        .on_click(cx.listener(|this, _, window, cx| this.sign_in_continue(window, cx))))
                    .when(hold, |el| el.child(Self::render_other_account(cx)))
                    .child(account)
            }
            Stage::Guest { user, servers, picked } => {
                let top = Self::render_account_top(Some(tr_shared("login_guest_tag", &[])), user.clone(), cx);
                let mut card = card.child(top).child(section_heading(tr_shared("login_guest_machines", &[])));
                if servers.is_empty() { card = card.child(muted(tr_shared("connect_machines_empty", &[]))); }
                let count = servers.iter().filter(|s| picked.contains(&s.id)).count();
                for server in servers.clone() {
                    card = card.child(Self::render_pick_row(server.id.clone(), server.label.clone(), guest_owner(&server.base_url), picked.contains(&server.id), cx));
                }
                card.child(enter_button("sign-in-enter", count, false).on_click(cx.listener(|this, _, window, cx| this.sign_in_enter_guest(window, cx))))
                    .child(div().text_center().text_xs().text_color(theme::muted()).whitespace_normal().child(tr_shared("login_guest_hint", &[])))
            }
        }
    }

    /// "Outras formas de entrar": o cabeçalho que abre e fecha; o conteúdo é o cartão de sempre.
    pub(super) fn render_sign_in_others(&self, cx: &mut Context<Self>) -> Div {
        let open = self.sign_in.others;
        div().flex().flex_wrap().justify_center().gap_2()
            .when(open, |el| el.pt_3().border_t_1().border_color(theme::glass_border()))
            .when(setup::supported() && self.api.is_none(), |el| el.child(tutorials::install()))
            .child(Button::new("sign-in-others").ghost().small().text_color(theme::accent_text()).when(open, |button| button.icon(IconName::ChevronDown))
                .label(tr_shared("login_other_ways", &[]))
                .on_click(cx.listener(|this, _, window, cx| {
                    (this.sign_in.others, this.sign_in.creating) = (!this.sign_in.others, false);
                    if matches!(this.sign_in.stage, Stage::Form) && let Some(form) = this.sign_in.form.as_ref() {
                        this.sign_in.error = None;
                        let first = if this.sign_in.others { &form.user } else { &form.email };
                        first.update(cx, |input, cx| input.focus(window, cx));
                    }
                    cx.notify();
                })))
    }
}

// As partes da tela por dados simples: a miniatura da novidade `entrar-pelo-connect` desenha com as mesmas.

/// O cartão da entrada: as partes abaixo, uma embaixo da outra.
pub(crate) fn sign_in_card() -> Div { div().flex().flex_col().gap_3() }

fn muted(text: String) -> Div { div().text_sm().text_color(theme::muted()).whitespace_normal().child(text) }

fn alert(text: String) -> Stateful<Div> {
    div().id("sign-in-error").role(Role::Alert).px_3().py(px(10.)).rounded(px(8.)).bg(theme::danger().alpha(0.12))
        .text_sm().text_color(theme::danger()).whitespace_normal().child(text)
}

/// A marca do Connect, o título e a frase do formulário.
pub(crate) fn form_heading(mark_id: &str, busy: bool, reduce_motion: bool) -> Div {
    div().flex().flex_col().gap_3()
        .child(div().flex().justify_center().pt_2().child(super::connect::connect_mark(mark_id, 56., busy, reduce_motion)))
        .child(div().text_center().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD).child(tr_shared("login_hangar_title", &[])))
        .child(div().text_center().text_sm().text_color(theme::muted()).whitespace_normal().child(tr_shared("login_hangar_subtitle", &[])))
}

pub(crate) fn form_field(label: String, input: impl IntoElement) -> Div {
    div().flex().flex_col().gap(px(4.)).child(div().text_xs().text_color(theme::muted()).child(label)).child(input)
}

/// O G colorido do Google; os ícones do kit são de uma cor só.
pub(super) fn google_logo() -> Arc<Image> {
    static LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| Arc::new(Image::from_bytes(ImageFormat::Svg,
        include_bytes!("../../assets/integrations-color/google.svg").to_vec())));
    LOGO.clone()
}

/// Claro nos dois temas, como o Google pede.
fn google_button(id: &'static str, cx: &App) -> Button {
    let label = tr_shared("login_google", &[]);
    let paper = gpui::white();
    Button::new(id).w_full().h(px(48.)).border_1().border_color(theme::border()).accessibility_label(label.clone())
        .custom(ButtonCustomVariant::new(cx).color(paper).foreground(gpui::black().alpha(0.87)).hover(paper.alpha(0.92)).active(paper.alpha(0.85)))
        .child(div().flex().items_center().gap(px(10.)).child(img(google_logo()).size(px(20.))).child(label))
}

/// Um computador em "Você entrou": o nome, a situação à direita e, embaixo, por que não entrou.
fn entered_row(id: &str, name: String, right: Option<AnyElement>, error: Option<String>) -> Stateful<Div> {
    div().id(SharedString::from(format!("sign-in-machine-{id}"))).flex().items_center().gap_3().px_3().min_h(px(52.)).py_2().rounded(px(10.))
        .border_1().border_color(theme::border())
        .child(chrome::small_icon(IconName::Monitor, 18., theme::muted()))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
            .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(name))
            .children(error.map(|error| div().text_xs().text_color(theme::danger_text()).whitespace_normal().child(error))))
        .children(right)
}

pub(crate) fn submit_button(id: &'static str, creating: bool, busy: bool) -> Button {
    Button::new(id).primary().w_full().loading(busy).disabled(busy)
        .label(tr_shared(if creating { "connect_sign_up" } else if busy { "login_entrando" } else { "login_entrar" }, &[]))
}

pub(crate) fn section_heading(text: String) -> Div { div().text_base().font_weight(FontWeight::SEMIBOLD).child(text) }

pub(crate) fn sign_out_button(id: &'static str) -> Button { Button::new(id).ghost().small().label(tr_shared("connect_sign_out", &[])) }

/// A conta (ou a convidada, com o selo `tag`) e o Sair.
pub(crate) fn account_top(tag: Option<String>, label: String, sign_out: Button) -> Div {
    div().flex().items_center().gap_2().text_sm().text_color(theme::muted())
        .when_some(tag, |el, tag| el.child(div().px_2().py(px(2.)).rounded_full().bg(theme::accent_dim()).text_xs()
            .text_color(theme::accent_text()).child(tag)))
        .child(label)
        .child(div().flex_1())
        .child(sign_out)
}

pub(crate) fn pick_checkbox(id: &str, title: String, on: bool, enabled: bool) -> Checkbox {
    Checkbox::new(SharedString::from(id.to_owned())).checked(on).disabled(!enabled).accessibility_label(title)
}

/// Uma máquina da escolha: o ponto de ligada (só nas da conta), nome, endereço e a marcação.
pub(crate) fn pick_row(title: String, subtitle: String, dot: Option<bool>, check: Checkbox) -> Div {
    div().flex().items_center().gap_3().px_3().py(px(10.)).rounded(px(10.)).border_1().border_color(theme::border())
        .when_some(dot, |el, online| el.child(div().size(px(9.)).rounded_full().flex_shrink_0()
            .bg(if online { theme::success() } else { theme::muted() })))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
            .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(title))
            .child(div().text_sm().text_color(theme::muted()).truncate().child(subtitle)))
        .child(check)
}

pub(crate) fn machine_subtitle(machine: &ConnectMachine) -> String {
    if machine.online { machine.host.clone() } else { tr_shared("connect_machine_off_now", &[]) }
}

pub(crate) fn enter_button(id: &'static str, count: usize, busy: bool) -> Button {
    Button::new(id).primary().w_full().loading(busy).disabled(busy || count == 0).label(enter_label(count))
}

#[cfg(test)]
mod tests {
    use super::{CodeRequest, LinkPlace, Loaded, Reply, Saved, SavedAccount, SignIn, check_device, email_code, failure_text, guest_owner,
        install_code, install_id_from, link_name, looks_like_email, email_failure, change_email_failure, new_client, normalize_name, parse_saved, recheck_device, request_code, reset_request, server_entry,
        starting_point};
    use crate::i18n::tr_shared;
    use hangar_connect_client::{AccountSession, Code, ConnectClient, DeviceKey, DeviceStatus, Error, MachineEntry, Request,
        Response, Transport};

    /// Responde pelo caminho e guarda os caminhos pedidos.
    struct Service { lookup: &'static str, login: (u16, &'static str), asked: std::sync::Arc<std::sync::Mutex<Vec<String>>> }

    impl Transport for Service {
        fn send(&self, request: Request) -> impl std::future::Future<Output = Result<Response, Error>> + Send {
            let path = request.url.trim_start_matches(hangar_connect_client::CONNECT_SERVICE_URL).to_owned();
            let (status, body) = match path.as_str() {
                "/v1/lookup" => (200, self.lookup),
                "/v1/login/email" => self.login,
                "/v1/devices/d1" => (200, r#"{"status":"pending"}"#),
                "/v1/devices/vencido" => (404, "{}"),
                "/v1/devices" => (200, r#"{"device_id":"d2","device_secret":"s-d2","status":"approved"}"#),
                "/v1/accounts/email" => (200, r#"{"email":"ana@exemplo.com","pending":null}"#),
                _ => (202, "{}"),
            };
            self.asked.lock().unwrap().push(path);
            std::future::ready(Ok(Response { status, body: body.as_bytes().to_vec(), ..Response::default() }))
        }
        fn sleep(&self, _: std::time::Duration) -> impl std::future::Future<Output = ()> + Send { std::future::ready(()) }
        fn now(&self) -> std::time::Instant { unreachable!("a recuperação não espera") }
    }

    /// O resultado da recuperação e os caminhos que ela pediu ao serviço.
    async fn reset(lookup: &'static str, login: &str) -> (Result<bool, String>, Vec<String>) {
        let asked = std::sync::Arc::default();
        let client = ConnectClient::new(Service { lookup, login: (202, "{}"), asked: std::sync::Arc::clone(&asked) });
        let result = reset_request(&client, login).await;
        (result, asked.lock().unwrap().clone())
    }

    #[tokio::test]
    async fn the_code_is_never_sent_to_a_guest_and_an_old_service_falls_back_to_the_password() {
        let ask = async |lookup: &'static str, login: (u16, &'static str)| {
            let asked = std::sync::Arc::default();
            let client = ConnectClient::new(Service { lookup, login, asked: std::sync::Arc::clone(&asked) });
            let result = request_code(&client, "ana@exemplo.com").await;
            (result, asked.lock().unwrap().len())
        };
        let sent = (202, r#"{"request_id":"r1"}"#);
        assert_eq!(ask(r#"{"kind":"guest","hosts":["casa.ana.hangar.dev.br"]}"#, sent).await, (Ok(CodeRequest::Guest), 1), "o código não chega a ser pedido");
        // Quem não tem conta recebe o código igual: é por ele que ela nasce.
        assert_eq!(ask(r#"{"kind":"none"}"#, sent).await, (Ok(CodeRequest::Sent("r1".into())), 2));
        assert_eq!(ask(r#"{"kind":"account"}"#, (404, "{}")).await, (Ok(CodeRequest::Password), 2));
        assert_eq!(ask(r#"{"kind":"account"}"#, (429, "{}")).await, (Err(tr_shared("connect_error_limit", &[])), 2));
    }

    #[tokio::test]
    async fn a_session_that_just_proved_the_email_replaces_the_device_that_was_waiting() {
        let check = async |proven: bool| {
            let service = Service { lookup: "{}", login: (202, "{}"), asked: std::sync::Arc::default() };
            let session = AccountSession { service_url: hangar_connect_client::CONNECT_SERVICE_URL.into(), token: "t".into(), name: None, device: Some(key("d1")) };
            match check_device(Ok(std::sync::Arc::new(ConnectClient::new(service))), session, Ok("0a1b".into()), proven, None).await {
                Reply::Device(Ok((session, status, email))) => (session.device.map(|key| key.id), status, email),
                _ => panic!("a conferência deste computador falhou"),
            }
        };
        assert_eq!(check(true).await, (Some("d2".to_owned()), DeviceStatus::Approved, Some("ana@exemplo.com".to_owned())));
        assert_eq!(check(false).await, (Some("d1".to_owned()), DeviceStatus::Pending, None), "por senha, segue esperando a liberação");
    }

    #[tokio::test]
    async fn an_expired_release_request_is_made_again_outside_the_sign_in() {
        for (device, kept) in [(Some(key("vencido")), "d2"), (None, "d2"), (Some(key("d1")), "d1")] {
            let asked = std::sync::Arc::default();
            let client = ConnectClient::new(Service { lookup: "{}", login: (202, "{}"), asked: std::sync::Arc::clone(&asked) });
            let session = AccountSession { service_url: hangar_connect_client::CONNECT_SERVICE_URL.into(), token: "t".into(), name: None, device };
            let (session, _) = recheck_device(std::sync::Arc::new(client), session, "0a1b".into()).await.expect("o serviço respondeu");
            assert_eq!(session.device.map(|key| key.id).as_deref(), Some(kept));
            assert!(!asked.lock().unwrap().iter().any(|path| path == "/v1/accounts/email"), "o e-mail já está guardado");
        }
    }

    #[tokio::test]
    async fn forgot_password_asks_nothing_for_a_guest_and_never_tells_if_the_account_exists() {
        let sent = vec!["/v1/lookup".to_string(), "/v1/accounts/password-reset".to_string()];
        assert_eq!(reset(r#"{"kind":"guest","hosts":["casa.ana.hangar.dev.br"]}"#, "lhais@casa").await, (Ok(false), vec!["/v1/lookup".to_string()]));
        assert_eq!(reset(r#"{"kind":"account"}"#, "jeff").await, (Ok(true), sent.clone()));
        // E-mail ou nome que não existe pede igual: a tela não diz se a conta existe.
        assert_eq!(reset(r#"{"kind":"none"}"#, "x@y.com").await, (Ok(true), sent));
    }

    #[test]
    fn a_sign_in_on_a_linking_screen_never_opens_the_connection_card() {
        assert!(SignIn { busy: true, ..SignIn::default() }.in_flow());
        for place in [LinkPlace::Page, LinkPlace::Setup] {
            assert!(!SignIn { place: Some(place), busy: true, ..SignIn::default() }.in_flow(), "{place:?}");
        }
    }

    #[test]
    fn the_link_always_has_a_name_the_service_takes() {
        assert_eq!(link_name("Notebook da Ana"), super::super::connect::machine_label("Notebook da Ana"));
        for unusable in ["", "   ", "***"] { assert_eq!(link_name(unusable), "computador", "{unusable:?}"); }
    }

    #[test]
    fn email_and_code_are_checked_before_leaving() {
        for good in ["a@b.co", " jeff@hangar.dev.br "] { assert!(looks_like_email(good), "{good}"); }
        for bad in ["", "jeff", "@b.co", "a@b", "a@.co", "a@b.", "a b@c.co", "a@b@c.co"] { assert!(!looks_like_email(bad), "{bad}"); }
        assert_eq!(email_code("123 456").as_deref(), Some("123456"));
        for bad in ["12345", "1234567", "12a456", ""] { assert_eq!(email_code(bad), None, "{bad}"); }
    }

    #[test]
    fn email_and_reset_failures_have_their_own_text() {
        let text = |code: Code, status: Option<u16>| failure_text(&Error::new(code, status), false);
        assert_eq!(text(Code::ConnectCodeMismatch, Some(401)), tr_shared("connect_email_code_wrong", &[]), "código errado não é senha errada");
        assert_eq!(text(Code::ConnectEmailTaken, Some(409)), tr_shared("connect_email_taken", &[]));
        assert_eq!(text(Code::ConnectEmailInvalid, Some(422)), tr_shared("connect_email_invalid", &[]));
        assert_eq!(text(Code::ConnectEmailUnavailable, Some(503)), tr_shared("connect_email_unavailable", &[]));
        assert_eq!(text(Code::ConnectRequestFailed, Some(422)), tr_shared("connect_account_rules", &[]), "nova senha fora da regra");
        assert_eq!(text(Code::ConnectTooManyAttempts, Some(429)), tr_shared("connect_error_limit", &[]));
        // Serviço antigo sem as rotas de e-mail: envio indisponível, nunca "recusado".
        assert_eq!(email_failure(&Error::new(Code::ConnectRequestFailed, Some(404))), tr_shared("connect_email_unavailable", &[]));
        assert_eq!(email_failure(&Error::new(Code::ConnectCodeMismatch, Some(401))), tr_shared("connect_email_code_wrong", &[]));
        // Senha atual errada ao trocar o e-mail tem a frase dela; o resto segue a das chamadas de e-mail.
        assert_eq!(change_email_failure(&Error::new(Code::CredentialsMismatch, Some(401))), tr_shared("connect_error_wrong_password", &[]));
        assert_eq!(change_email_failure(&Error::new(Code::ConnectRequestFailed, Some(404))), tr_shared("connect_email_unavailable", &[]));
    }

    /// A recuperação manda o login como o login da conta: nome em minúsculas, e o e-mail continua inteiro.
    #[test]
    fn reset_login_is_normalized_without_breaking_an_email() {
        assert_eq!(normalize_name(" Jeff "), "jeff");
        assert_eq!(normalize_name(" Ana.Souza+hangar@Mail.COM "), "ana.souza+hangar@mail.com");
    }

    #[test]
    fn install_code_matches_the_shared_cases() {
        let cases: Vec<serde_json::Value> = serde_json::from_str(include_str!("../../../packages/core/src/installCode.fixtures.json")).unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            assert_eq!(install_code(case["install_id"].as_str().unwrap()), case["code"].as_str().unwrap());
        }
    }

    #[test]
    fn wrong_name_or_password_has_one_text_and_network_has_its_own() {
        let mismatch = tr_shared("login_credentials_mismatch", &[]);
        assert_eq!(failure_text(&Error::new(Code::CredentialsMismatch, Some(401)), false), mismatch);
        assert_eq!(failure_text(&Error::new(Code::ConnectRequestFailed, Some(401)), false), mismatch);
        let network = failure_text(&Error::network("timeout"), false);
        assert_eq!(network, tr_shared("connect_error_network", &[]));
        assert_ne!(network, mismatch, "máquina fora do ar não pode parecer senha errada");
        assert_eq!(failure_text(&Error::new(Code::SyncVaultUnreadable, None), false), tr_shared("login_guest_unavailable", &[]));
        assert_eq!(failure_text(&Error::new(Code::ConnectRequestFailed, Some(409)), true), tr_shared("connect_error_name_taken", &[]));
        assert_eq!(failure_text(&Error::new(Code::ConnectRequestFailed, Some(502)), false), tr_shared("connect_error_unavailable", &[]));
    }

    #[test]
    fn guest_machine_says_whose_it_is() {
        assert_eq!(guest_owner("https://notebook.jeffersonfelizardo.hangar.dev.br"), tr_shared("login_guest_owner", &[("owner", "jeffersonfelizardo")]));
        assert_eq!(guest_owner("https://casa.tail.ts.net"), "casa.tail.ts.net");
    }

    #[test]
    fn entered_machine_is_saved_with_the_device_credential() {
        let entry = MachineEntry { id: "m1".into(), label: "notebook".into(), base_url: "https://notebook.jeff.hangar.dev.br".into(),
            token: "device-token".into(), device_id: "d1".into() };
        let server = server_entry("srv-1".into(), entry.label, entry.base_url, entry.token);
        assert_eq!((server.address.as_str(), server.token.as_str(), server.label.as_str()), ("https://notebook.jeff.hangar.dev.br", "device-token", "notebook"));
        assert!(!server.invite && !server.disabled && server.connect.is_none());
    }

    #[test]
    fn saved_account_keeps_the_device_and_the_install_id() {
        let session = AccountSession { service_url: "https://connect.hangar.dev.br".into(), token: "t".into(), name: None,
            device: Some(DeviceKey { id: "d".into(), secret: "s".into() }) };
        let mut saved = Saved { install_id: "0a1b".into(), ..Saved::default() };
        saved.keep(Some(SavedAccount { name: "jeff".into(), email: Some("jeff@exemplo.com".into()), session }));
        let back: Saved = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(back == saved);
        assert_eq!(back.account.map(|account| account.label()).as_deref(), Some("jeff@exemplo.com"));
        // Guardada antes de haver e-mail: lê, e a tela mostra o nome.
        let old: Saved = serde_json::from_str(r#"{"install_id":"0a1b","account":{"name":"jeff","session":{"service_url":"s","token":"t"}}}"#).unwrap();
        assert_eq!(old.account.map(|account| account.label()).as_deref(), Some("jeff"));
        // Sem conta, o id desta instalação continua: sair não muda o código da próxima liberação.
        let out: Saved = serde_json::from_str(r#"{"install_id":"0a1b"}"#).unwrap();
        assert!(out.account.is_none() && out.device.is_none() && out.install_id == "0a1b");
    }

    #[test]
    fn a_saved_file_that_exists_but_does_not_read_is_never_a_first_access() {
        assert!(matches!(parse_saved(Err(std::io::ErrorKind::NotFound.into())), Loaded::Missing));
        assert!(matches!(parse_saved(Err(std::io::ErrorKind::PermissionDenied.into())), Loaded::Unreadable("read_failed")));
        assert!(matches!(parse_saved(Ok(b"{nao e json".to_vec())), Loaded::Unreadable("parse_failed")));
        assert!(matches!(parse_saved(Ok(br#"{"install_id":"0a1b"}"#.to_vec())), Loaded::Read(ref saved) if saved.install_id == "0a1b"));
        // Só o arquivo que falta começa calado; o ilegível leva o código para o diário e o aviso para a tela.
        assert_eq!(starting_point(Loaded::Missing).1, None);
        let (saved, unread) = starting_point(Loaded::Unreadable("parse_failed"));
        assert_eq!(unread, Some("parse_failed"));
        assert!(saved.account.is_none() && saved.install_id.is_empty(), "nada do arquivo ilegível é inventado");
        let read = Saved { install_id: "0a1b".into(), ..Saved::default() };
        assert!(starting_point(Loaded::Read(read.clone())) == (read, None));
    }

    #[test]
    fn no_secure_random_is_an_error_never_an_empty_id() {
        assert_eq!(install_id_from(Err(std::io::Error::other("sem fonte"))), Err("connect_secure_random_unavailable"));
        assert_eq!(install_id_from(Ok([0xab; 16])), Ok("ab".repeat(16)));
    }

    #[tokio::test]
    async fn a_new_request_without_the_install_id_is_not_sent() {
        let session = AccountSession { service_url: "http://127.0.0.1:9".into(), token: "t".into(), name: None, device: None };
        let client = new_client().expect("cliente do Connect");
        let reply = check_device(Ok(client), session, Err("sem gerador".into()), false, None).await;
        // Mandado, o pedido daria a frase da rede, não a do gerador.
        assert!(matches!(reply, Reply::Device(Err(ref error)) if error == "sem gerador"));
    }

    fn key(id: &str) -> DeviceKey { DeviceKey { id: id.into(), secret: format!("s-{id}") } }

    fn account(name: &str, device: Option<DeviceKey>) -> SavedAccount {
        SavedAccount { name: name.into(), email: None, session: AccountSession { service_url: "https://connect.hangar.dev.br".into(), token: "t".into(), name: None, device } }
    }

    #[test]
    fn signing_out_keeps_the_device_for_the_same_account() {
        let mut saved = Saved { install_id: "0a1b".into(), ..Saved::default() };
        saved.keep(Some(account("jeff", Some(key("d1")))));
        saved.keep(None);
        let back: Saved = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(back.account.is_none());
        assert_eq!(back.device_for("jeff", "https://connect.hangar.dev.br"), Some(key("d1")), "sair não apaga a credencial");
        assert_eq!(back.device_for("outra", "https://connect.hangar.dev.br"), None, "outra conta pede a dela");
        assert_eq!(back.device_for("jeff", "https://outro.servico"), None);
        // Entrar sem credencial (conta nova) não apaga a guardada; a registrada depois a troca.
        saved.keep(Some(account("outra", None)));
        assert_eq!(saved.device_for("jeff", "https://connect.hangar.dev.br"), Some(key("d1")));
        saved.keep(Some(account("outra", Some(key("d2")))));
        assert_eq!(saved.device_for("outra", "https://connect.hangar.dev.br"), Some(key("d2")));
    }

    #[test]
    fn a_recheck_of_another_account_changes_nothing() {
        let mut saved = Saved { install_id: "0a1b".into(), ..Saved::default() };
        let of = |token: &str, device| AccountSession { token: token.into(), ..account("", device).session };
        assert!(saved.rechecked(of("t", Some(key("d1"))), DeviceStatus::Approved).is_none(), "sem conta não há o que conferir");
        saved.keep(Some(account("nova", Some(key("d2")))));
        assert!(saved.rechecked(of("antiga", Some(key("d1"))), DeviceStatus::Revoked).is_none());
        assert!(saved.rechecked(of("t", Some(key("d2"))), DeviceStatus::Approved).is_none(), "igual não é regravada");
        let fresh = saved.rechecked(of("t", Some(key("d3"))), DeviceStatus::Pending).unwrap();
        assert_eq!((fresh.device_for("nova", "https://connect.hangar.dev.br"), fresh.install_id.as_str()), (Some(key("d3")), "0a1b"));
    }

    #[test]
    fn a_revoked_device_is_dropped_and_an_approved_one_stays() {
        let mut saved = Saved { install_id: "0a1b".into(), ..Saved::default() };
        saved.answered(account("jeff", Some(key("d1"))), DeviceStatus::Approved);
        saved.keep(None);
        assert_eq!(saved.device_for("jeff", "https://connect.hangar.dev.br"), Some(key("d1")));
        saved.answered(account("jeff", Some(key("d1"))), DeviceStatus::Revoked);
        assert!(saved.account.is_some(), "a conta fica para a tela da perda do acesso");
        saved.keep(None);
        assert_eq!(saved.device_for("jeff", "https://connect.hangar.dev.br"), None, "revogada não é reaproveitada");
        // 404: o pedido novo chega com outra credencial, que troca a antiga.
        saved.answered(account("jeff", Some(key("d2"))), DeviceStatus::Pending);
        assert_eq!(saved.device_for("jeff", "https://connect.hangar.dev.br"), Some(key("d2")));
    }
}
