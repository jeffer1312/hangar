//! Ligação desta máquina: o que o serviço do Connect entregou, em `~/.hangar/connect/connect.json`.
//!
//! A chave de máquina e o token do `frps` ficam só aqui. A senha da conta nunca entra.
use std::io;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use axum::http::StatusCode;
use base64::Engine;
use serde::{Deserialize, Serialize};

use hangar_connect_client::{AccountSession, Code, ConnectClient, ReqwestTransport, derive_hook_host};

use super::ConnectError;
use super::config::{frps_endpoint, valid_host, valid_label, valid_secret};
use super::devices::ServiceIdentity;

const STATE_FILE: &str = "connect.json";
const LAST_FILE: &str = "last-link.json";
const SERVICE_TIMEOUT: Duration = Duration::from_secs(30);
/// Lista da conta maior que isso não é lida, nem em parte: corte no meio deixaria revogado de fora.
const SERVICE_MAX_BODY: usize = 1024 * 1024;
/// A caixa de avisos manda até 4 MiB de texto base64 por resposta.
const INBOX_MAX_BODY: usize = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkRequest {
    pub service_url: String,
    pub account: String,
    #[serde(default)]
    pub password: String,
    /// Sessão da conta já aberta no app, no lugar da senha: quem entrou pelo e-mail ou pelo Google não tem uma.
    #[serde(default)]
    pub session_token: Option<String>,
    /// Nome já usado por outro computador da conta é recusado, em vez de tomar o lugar dele.
    #[serde(default)]
    pub only_new: bool,
    pub machine_name: String,
    #[serde(default)]
    pub create_account: bool,
    /// Só com `create_account`: nasce pendente e o serviço manda o código.
    #[serde(default)]
    pub email: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Linked {
    pub service_url: String,
    pub account: String,
    pub machine_id: String,
    pub machine_key: String,
    pub host: String,
    pub guest_host: String,
    pub preview_host: String,
    /// Ausente em ligações antigas gravadas no disco: deriva de `host` em [`Self::resolved_hook_host`].
    #[serde(default)]
    pub hook_host: Option<String>,
    pub frps_addr: String,
    pub frps_token: String,
    /// Base64, como veio do serviço.
    pub service_public_key: String,
    /// O primeiro convite já pediu o site do convidado. Fica: cada host gasta um certificado do limite semanal.
    #[serde(default)]
    pub guest_published: bool,
    /// Como `guest_published`, para o site da prévia de porta.
    #[serde(default)]
    pub preview_published: bool,
    /// Como `guest_published`, para o site de webhooks (`--hook`).
    #[serde(default)]
    pub hook_published: bool,
}

impl Linked {
    /// Ligação válida para os testes; cada um troca só o que importa a ele.
    #[cfg(test)]
    pub(crate) fn sample() -> Self {
        Self {
            service_url: "https://connect.hangar.dev.br".into(),
            account: "acme".into(),
            machine_id: "pc-a".into(),
            machine_key: "chave-da-maquina-0123".into(),
            host: "pc-a.acme.hangar.dev.br".into(),
            guest_host: "pc-a--guest.acme.hangar.dev.br".into(),
            preview_host: "pc-a--preview.acme.hangar.dev.br".into(),
            hook_host: None,
            frps_addr: "connect.hangar.dev.br:443".into(),
            frps_token: "token-do-frps-0123456".into(),
            service_public_key: base64::engine::general_purpose::STANDARD.encode([7u8; 32]),
            guest_published: false,
            preview_published: false,
            hook_published: false,
        }
    }

    pub(super) fn invalid() -> ConnectError {
        ConnectError::new(StatusCode::BAD_GATEWAY, "connect_service_invalid", "o serviço do Connect devolveu uma ligação inválida")
    }

    /// Host público de webhooks desta máquina: usa o salvo ou deriva `<máquina>--hook.<conta>.<domínio>` de `host`.
    pub fn resolved_hook_host(&self) -> Option<String> {
        self.hook_host.clone().or_else(|| derive_hook_host(&self.host)).filter(|host| valid_host(host))
    }

    fn public_key(&self) -> Option<[u8; 32]> {
        base64::engine::general_purpose::STANDARD.decode(&self.service_public_key).ok()?.try_into().ok()
    }

    /// Vale também para o que veio do disco: tudo aqui acaba cru no TOML e no Caddyfile.
    pub fn validate(&self) -> Result<(), ConnectError> {
        let hook_ok = self.hook_host.as_deref().is_none_or(valid_host) && self.resolved_hook_host().is_some();
        let names = valid_label(&self.account) && valid_label(&self.machine_id)
            && self.host.matches('.').count() >= 2 && valid_host(&self.host)
            && valid_host(&self.guest_host) && valid_host(&self.preview_host) && hook_ok
            && frps_endpoint(&self.frps_addr).is_some();
        let secrets = valid_secret(&self.machine_key) && valid_secret(&self.frps_token);
        if names && secrets && self.public_key().is_some() { Ok(()) } else { Err(Self::invalid()) }
    }

    pub fn identity(&self) -> Result<ServiceIdentity, ConnectError> {
        Ok(ServiceIdentity {
            public_key: self.public_key().ok_or_else(Self::invalid)?,
            machine_id: self.machine_id.clone(),
            account: self.account.clone(),
        })
    }
}

fn io_failed(code: &'static str, what: &str, cause: &io::Error) -> ConnectError {
    ConnectError::new(StatusCode::INTERNAL_SERVER_ERROR, code, format!("{what}: {cause}"))
}

fn private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    // `0600` não protege no Windows: a pasta só abre para o usuário e o que nasce dentro herda.
    #[cfg(windows)]
    hangar_core::private_acl::restrict_path(dir, "OICI")?;
    Ok(())
}

/// Antes de qualquer segredo: falha aqui recusa a gravação, nunca grava aberto.
pub fn protect(dir: &Path) -> Result<(), ConnectError> {
    private_dir(dir).map_err(|cause| io_failed("connect_private_failed", "não consegui proteger a pasta do Connect", &cause))
}

pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), ConnectError> {
    hangar_core::fs::atomic_write(path, bytes)
        .map_err(|cause| io_failed("connect_private_failed", "não consegui gravar o arquivo do Connect", &cause))
}

fn unreadable(cause: &str) -> ConnectError {
    ConnectError::new(StatusCode::INTERNAL_SERVER_ERROR, "connect_state_unreadable", format!("a ligação do Connect não foi lida ({cause})"))
}

/// `None` é só arquivo ausente: ilegível não vale como "não ligado". A causa do serde fica fora do log e do
/// erro, porque cita trechos do arquivo.
pub fn read(dir: &Path) -> Result<Option<Linked>, ConnectError> {
    let path = dir.join(STATE_FILE);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            tracing::warn!(code = "connect_state_unreadable", kind = ?error.kind(), "estado do Connect ilegível");
            return Err(unreadable(&error.kind().to_string()));
        }
    };
    match serde_json::from_slice::<Linked>(&bytes).ok().filter(|linked| linked.validate().is_ok()) {
        Some(linked) => Ok(Some(linked)),
        None => {
            tracing::warn!(code = "connect_state_unreadable", "estado do Connect ilegível");
            Err(unreadable("conteúdo inválido"))
        }
    }
}

/// Ligação nova por cima de uma ilegível: a antiga fica ao lado, para quem quiser recuperar.
pub fn set_aside(dir: &Path) -> Result<(), ConnectError> {
    std::fs::rename(dir.join(STATE_FILE), dir.join(format!("{STATE_FILE}.bad")))
        .map_err(|cause| io_failed("connect_state_unreadable", "não consegui guardar a ligação ilegível do Connect", &cause))
}

pub fn write(dir: &Path, linked: &Linked) -> Result<(), ConnectError> {
    protect(dir)?;
    let bytes = serde_json::to_vec_pretty(linked).map_err(|_| Linked::invalid())?;
    write_private(&dir.join(STATE_FILE), &bytes)
}

fn already_gone(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn forget_failed(cause: &io::Error) -> ConnectError {
    io_failed("connect_forget_failed", "não consegui apagar a ligação do Connect", cause)
}

/// O nome que esta máquina teve na conta e o hash da chave dela. O serviço guarda o nome depois de desligar: sem isto,
/// religar o acharia ocupado e criaria outro computador. A chave prova que ele ainda é desta, e não de outra que o tomou.
#[derive(Deserialize, Serialize)]
struct LastLink { service_url: String, account: String, machine_id: String, key_hash: String }

fn last_link(dir: &Path) -> Option<LastLink> {
    std::fs::read(dir.join(LAST_FILE)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

/// O nome que esta máquina teve e a conta dele: quem a religa pede o mesmo, senão ela viraria outro computador.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PreviousName {
    pub account: String,
    pub machine_id: String,
    /// Quando ela saiu dele, em segundos Unix.
    #[serde(skip)]
    pub until: u64,
}

pub fn previous_name(dir: &Path) -> Option<PreviousName> {
    let last = last_link(dir)?;
    // O arquivo só é escrito ao desligar.
    let until = std::fs::metadata(dir.join(LAST_FILE)).and_then(|file| file.modified()).ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(PreviousName { account: last.account, machine_id: last.machine_id, until })
}

/// O hash da chave anterior, quando o pedido volta ao nome que esta máquina já teve nesta conta.
pub fn previous_key(dir: &Path, request: &LinkRequest) -> Option<String> {
    let last = last_link(dir)?;
    (last.service_url == request.service_url.trim().trim_end_matches('/') && last.account == request.account
        && last.machine_id == request.machine_name).then_some(last.key_hash)
}

fn key_hash(key: &str) -> String {
    ring::digest::digest(&ring::digest::SHA256, key.as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn remove(dir: &Path) -> Result<(), ConnectError> {
    if let Ok(Some(linked)) = read(dir) {
        let last = LastLink { key_hash: key_hash(&linked.machine_key), service_url: linked.service_url, account: linked.account, machine_id: linked.machine_id };
        let saved = serde_json::to_vec(&last).map_err(|_| Linked::invalid()).and_then(|bytes| write_private(&dir.join(LAST_FILE), &bytes));
        if let Err(error) = saved {
            tracing::warn!(code = error.code, "o nome desta máquina na conta não foi guardado");
        }
    }
    already_gone(std::fs::remove_file(dir.join(STATE_FILE))).map_err(|cause| forget_failed(&cause))
}

/// O que sobra da ligação depois dos filhos parados. `caddy/` guarda a chave TLS do host.
pub fn remove_files(dir: &Path) -> Result<(), ConnectError> {
    for name in ["frpc.toml", "Caddyfile", "frpc.pid", "caddy.pid"] {
        already_gone(std::fs::remove_file(dir.join(name))).map_err(|cause| forget_failed(&cause))?;
    }
    already_gone(std::fs::remove_dir_all(dir.join("caddy"))).map_err(|cause| forget_failed(&cause))
}

pub(super) fn service_base(raw: &str) -> Result<reqwest::Url, ConnectError> {
    let refused = || ConnectError::new(StatusCode::BAD_REQUEST, "connect_service_url_invalid", "endereço do serviço inválido");
    let url = reqwest::Url::parse(raw.trim()).map_err(|_| refused())?;
    // A senha da conta vai neste pedido: em claro, só sem sair da máquina.
    let local = url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "localhost"));
    if !(url.scheme() == "https" || local) || !url.username().is_empty() || url.password().is_some() {
        return Err(refused());
    }
    Ok(url)
}

/// Um `reqwest` para todos os pedidos desta máquina ao serviço, que guarda as conexões abertas. Sem seguir
/// redirecionamento: a senha da conta e a chave da máquina iriam junto para outro endereço. `None`: TLS indisponível.
pub fn service_client(timeout: Duration) -> Option<ConnectClient<ReqwestTransport>> {
    client(timeout, SERVICE_MAX_BODY)
}

/// O mesmo cliente, para as respostas grandes da caixa de avisos.
pub fn inbox_client(timeout: Duration) -> Option<ConnectClient<ReqwestTransport>> {
    client(timeout, INBOX_MAX_BODY)
}

fn client(timeout: Duration, max_body: usize) -> Option<ConnectClient<ReqwestTransport>> {
    static TRANSPORT: OnceLock<Option<ReqwestTransport>> = OnceLock::new();
    let transport = TRANSPORT.get_or_init(|| ReqwestTransport::new(hangar_core::net::http_client()).ok());
    transport.clone().map(|transport| ConnectClient::new(transport.with_max_body(max_body)).with_timeout(timeout))
}

/// Base do serviço já conferida por [`service_base`], com a chave desta máquina no lugar da sessão da conta.
pub fn machine_session(linked: &Linked) -> Result<AccountSession, ConnectError> {
    let base = service_base(&linked.service_url)?;
    Ok(AccountSession { service_url: base.as_str().trim_end_matches('/').to_owned(), token: linked.machine_key.clone(), name: None, device: None })
}

fn service_refused(status: u16) -> ConnectError {
    let (status, code, msg) = match status {
        401 => (StatusCode::UNAUTHORIZED, "connect_login_refused", "conta ou senha recusada pelo serviço do Connect"),
        403 => (StatusCode::FORBIDDEN, "connect_machine_limit", "a conta chegou ao limite de máquinas"),
        409 => (StatusCode::CONFLICT, "connect_machine_conflict", "o serviço do Connect recusou: o registro mudou ao mesmo tempo; tente de novo"),
        429 => (StatusCode::TOO_MANY_REQUESTS, "connect_service_busy", "o serviço do Connect pediu para esperar; tente mais tarde"),
        400 | 422 => (StatusCode::BAD_REQUEST, "connect_service_refused", "o serviço do Connect recusou o nome da conta ou da máquina"),
        _ => (StatusCode::BAD_GATEWAY, "connect_service_failed", "o serviço do Connect falhou"),
    };
    ConnectError::new(status, code, msg)
}

/// Falha do cliente do Connect na forma das rotas: com resposta, pelo status; sem resposta, fora do ar.
fn service_failed(error: hangar_connect_client::Error) -> ConnectError {
    match (error.code(), error.status()) {
        (Code::ConnectEmailInvalid, _) => return ConnectError::new(StatusCode::BAD_REQUEST, "connect_email_invalid", "e-mail inválido"),
        (Code::ConnectEmailTaken, _) => return ConnectError::new(StatusCode::CONFLICT, "connect_email_taken", "o e-mail já está em outra conta"),
        (Code::ConnectEmailUnavailable, _) => {
            return ConnectError::new(StatusCode::SERVICE_UNAVAILABLE, "connect_email_unavailable", "o serviço do Connect está sem envio de e-mail");
        }
        (Code::ConnectMachineTaken, _) => {
            return ConnectError::new(StatusCode::CONFLICT, "connect_machine_taken", "já existe um computador com esse nome na conta");
        }
        _ => {}
    }
    match error.status() {
        Some(status) => service_refused(status),
        None if error.code() == Code::NetworkFailed => {
            tracing::warn!(code = "connect_service_unreachable", "serviço do Connect fora: {}", error.cause().unwrap_or_default());
            ConnectError::new(StatusCode::BAD_GATEWAY, "connect_service_unreachable", "o serviço do Connect não respondeu")
        }
        None => Linked::invalid(),
    }
}

fn login_email(raw: &str) -> bool {
    let s = raw.trim();
    s.len() <= 254 && !s.chars().any(|c| c.is_whitespace() || c.is_control())
        && s.split_once('@').is_some_and(|(local, domain)| !local.is_empty() && !domain.contains('@') && domain.contains('.'))
}

/// Entra na conta (ou a cria, com `create_account`) e registra a máquina. O serviço troca a chave a cada registro: quem chama precisa gravar o resultado.
/// `previous`: o de [`previous_key`]. `signed_in`: a conta aceitou e falta registrar a máquina.
pub async fn register(request: &LinkRequest, previous: Option<&str>, signed_in: impl FnOnce()) -> Result<Linked, ConnectError> {
    let base = service_base(&request.service_url)?;
    let account_ok = if request.create_account { valid_label(&request.account) } else { valid_label(&request.account) || login_email(&request.account) };
    if !account_ok || !valid_label(&request.machine_name) {
        return Err(ConnectError::new(StatusCode::BAD_REQUEST, "connect_name_invalid", "nome de conta ou de máquina inválido"));
    }
    let client = service_client(SERVICE_TIMEOUT)
        .ok_or_else(|| ConnectError::new(StatusCode::INTERNAL_SERVER_ERROR, "connect_service_unreachable", "cliente HTTP indisponível"))?;
    let service_url = base.as_str().trim_end_matches('/').to_owned();
    // Criar a conta já devolve a sessão dela, no mesmo formato do login.
    let session = if let Some(token) = request.session_token.as_deref().filter(|token| !token.is_empty()) {
        // O endereço da máquina leva o nome da conta: com o e-mail no lugar dele a ligação gravada sairia errada.
        if !valid_label(&request.account) {
            return Err(ConnectError::new(StatusCode::BAD_REQUEST, "connect_name_invalid", "nome de conta ou de máquina inválido"));
        }
        Ok(AccountSession { service_url: service_url.clone(), token: token.to_owned(), name: Some(request.account.clone()), device: None })
    } else if request.create_account {
        client.sign_up(&service_url, &request.account, &request.password, request.email.as_deref()).await
    } else {
        client.sign_in(&service_url, &request.account, &request.password).await
    };
    let session = session.map_err(service_failed)
        .map_err(|error| if request.create_account && error.status == StatusCode::CONFLICT && error.code != "connect_email_taken" {
            ConnectError::new(StatusCode::CONFLICT, "connect_account_taken", "já existe uma conta com esse nome")
        } else { error })?;
    let account = session.name.clone().unwrap_or_else(|| request.account.clone());
    signed_in();
    let machine = client.register_machine(&session, &request.machine_name, request.only_new, previous).await.map_err(service_failed)
        // A conta nasceu: criar de novo daria nome já usado, então quem chama passa a entrar nela.
        .map_err(|error| if request.create_account {
            ConnectError::new(error.status, "connect_account_created_link_failed", format!("conta criada; entre com ela para ligar este computador ({})", error.msg))
        } else { error })?;
    let hook_host = machine.hook_host.or_else(|| derive_hook_host(&machine.host));
    let linked = Linked {
        service_url,
        account,
        machine_id: machine.machine_id,
        machine_key: machine.machine_key,
        host: machine.host,
        guest_host: machine.guest_host,
        preview_host: machine.preview_host,
        hook_host,
        frps_addr: machine.frps_addr,
        frps_token: machine.frps_token,
        service_public_key: machine.service_public_key,
        guest_published: false,
        preview_published: false,
        hook_published: false,
    };
    linked.validate()?;
    Ok(linked)
}

#[cfg(test)]
mod tests {
    use hangar_connect_client::{Code, Error};

    /// Só o nome que esta máquina teve, na mesma conta, volta sem ser tratado como de outro computador.
    #[test]
    fn turning_connect_on_again_takes_the_old_name_back() {
        let dir = tempfile::tempdir().unwrap();
        let linked = super::Linked::sample();
        let request = |account: &str, name: &str| super::LinkRequest { service_url: linked.service_url.clone(), account: account.into(),
            password: String::new(), session_token: Some("t".into()), only_new: true, machine_name: name.into(), create_account: false, email: None };
        assert_eq!(super::previous_key(dir.path(), &request("acme", "pc-a")), None, "nunca foi ligada");
        assert_eq!(super::previous_name(dir.path()), None);
        super::write(dir.path(), &linked).unwrap();
        super::remove(dir.path()).unwrap();
        assert_eq!(super::previous_key(dir.path(), &request("acme", "pc-a")), Some(super::key_hash(&linked.machine_key)));
        let previous = super::previous_name(dir.path()).unwrap();
        assert_eq!((previous.account.as_str(), previous.machine_id.as_str()), ("acme", "pc-a"));
        assert_eq!(super::previous_key(dir.path(), &request("acme", "pc-b")), None);
        assert_eq!(super::previous_key(dir.path(), &request("outra", "pc-a")), None);
        let kept = std::fs::read_to_string(dir.path().join(super::LAST_FILE)).unwrap();
        assert!(!kept.contains(&linked.machine_key), "a chave não fica no disco");
    }

    /// Recusa de e-mail tem código próprio: a tela diz o motivo, não "o serviço recusou".
    #[test]
    fn email_refusals_keep_their_own_code() {
        let code = |code: Code, status: u16| super::service_failed(Error::new(code, Some(status))).code;
        assert_eq!(code(Code::ConnectEmailTaken, 409), "connect_email_taken");
        assert_eq!(code(Code::ConnectEmailInvalid, 422), "connect_email_invalid");
        assert_eq!(code(Code::ConnectEmailUnavailable, 503), "connect_email_unavailable");
    }

    #[test]
    fn login_email_accepts_emails_and_rejects_noise() {
        assert!(super::login_email("ana@exemplo.com"));
        assert!(super::login_email(" Ana.Souza+1@Mail.BR "));
        assert!(!super::login_email("acme"));
        assert!(!super::login_email("@exemplo.com"));
        assert!(!super::login_email("ana@exemplo"));
        assert!(!super::login_email("ana @exemplo.com"));
    }
}
