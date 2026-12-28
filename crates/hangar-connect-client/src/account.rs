//! Conta do Connect: login, nome (conta ou convidado), máquinas e a liberação única deste aparelho.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::client::{CONNECT_DOMAIN, ConnectClient, filled, segment};
use crate::error::{Code, Error, fail, fail_with};
use crate::sync_login::VaultServer;
use crate::transport::{Method, Transport};

const GOOGLE_AUTHORIZE: &str = "https://accounts.google.com/";

/// Credencial deste aparelho na conta (`POST /v1/devices`); vai ao serviço, nunca à máquina.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceKey {
    pub id: String,
    pub secret: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountSession {
    pub service_url: String,
    pub token: String,
    /// Nome canônico devolvido por `POST /v1/sessions`; serviço antigo não manda.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceKey>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectMachine {
    pub machine_id: String,
    pub name: String,
    pub host: String,
    pub online: bool,
    /// `pending`: o computador ainda espera a liberação da conta. Serviço antigo não manda.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_status: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceStatus {
    Pending,
    Approved,
    Revoked,
}

/// Linha de `GET /v1/devices`; tempos em segundos, com fração (o serviço grava o relógio inteiro).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AccountDevice {
    pub device_id: String,
    pub name: String,
    /// `pending`, `approved` ou `revoked`. Texto: um estado novo no serviço não derruba a lista toda.
    pub status: String,
    /// `machine` (PC da conta) ou `device`; serviço antigo não manda e todo mundo é aparelho.
    #[serde(default = "device_kind")]
    pub kind: String,
    pub created_at: f64,
    #[serde(default)]
    pub approved_at: Option<f64>,
    #[serde(default)]
    pub revoked_at: Option<f64>,
    /// O código que o aparelho mostra, pronto do serviço (que nunca manda o `install_id`); ausente em serviço antigo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_code: Option<String>,
    /// Último pedido do aparelho ao serviço, com a credencial dele; serviço antigo não manda.
    #[serde(default)]
    pub last_used: Option<f64>,
    /// Cidade aproximada do último endereço, escrita pelo serviço; sem a base de localização vem nula.
    #[serde(default)]
    pub city: Option<String>,
    /// Emulador ou simulador, decidido pelo serviço a partir do nome. Nulo vale `false`, como no app.
    #[serde(default, deserialize_with = "false_when_null")]
    pub test: bool,
    /// Entrou sozinho, pela prova do e-mail, sem outro aparelho liberar.
    #[serde(default)]
    pub self_approved: bool,
    /// O login com que entrou: o PC e o app dele têm o mesmo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
}

/// Entrada pelo código do e-mail ou pelo Google. `created`: o e-mail ainda não tinha conta.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedIn {
    pub session: AccountSession,
    pub created: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountSettings {
    /// Quem entrar espera a liberação, mesmo tendo provado o e-mail.
    pub require_approval: bool,
    #[serde(default)]
    pub has_password: bool,
    /// O serviço tem o vínculo com o Google; serviço antigo não manda.
    #[serde(default)]
    pub google_available: bool,
    #[serde(default)]
    pub google: Option<LinkedGoogle>,
}

/// Google que abre esta conta.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedGoogle {
    pub email: String,
    /// `false`: é o do próprio e-mail da conta, que a abriria de qualquer jeito.
    pub removable: bool,
}

/// Resposta do vínculo, no formato do serviço.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum GoogleLink {
    /// O e-mail do Google que já abre outra conta com computadores: nada mudou.
    Taken { taken: String },
    Linked(AccountSettings),
}

fn false_when_null<'de, D: serde::Deserializer<'de>>(value: D) -> Result<bool, D::Error> {
    Ok(Option::<bool>::deserialize(value)?.unwrap_or(false))
}

impl AccountDevice {
    pub fn is_revoked(&self) -> bool {
        self.status == "revoked"
    }
}

fn device_kind() -> String {
    "device".to_owned()
}

/// O que o serviço entrega ao registrar uma máquina (`POST /v1/machines`). A chave troca a cada registro.
#[derive(Clone, Deserialize)]
pub struct MachineRegistration {
    pub machine_id: String,
    pub machine_key: String,
    pub host: String,
    pub guest_host: String,
    pub preview_host: String,
    /// Ausente em serviço antigo: o chamador deriva `<máquina>--hook.<conta>.<domínio>` do `host`.
    #[serde(default)]
    pub hook_host: Option<String>,
    pub frps_addr: String,
    pub frps_token: String,
    pub service_public_key: String,
}

/// Deriva `<máquina>--hook.<conta>.<domínio>` a partir de `<máquina>.<conta>.<domínio>`.
pub fn derive_hook_host(host: &str) -> Option<String> {
    let (machine, rest) = host.split_once('.')?;
    (!machine.is_empty() && rest.contains('.')).then(|| format!("{machine}--hook.{rest}"))
}

/// E-mail confirmado da conta e o que ainda espera o código.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountEmail {
    pub email: Option<String>,
    pub pending: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameLookup {
    Account,
    /// As máquinas que guardam o cofre do convidado, sem esquema.
    Guest { hosts: Vec<String> },
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignInResult {
    Account(AccountSession),
    Guest { host: String, servers: Vec<VaultServer> },
}

impl<T: Transport> ConnectClient<T> {
    /// Pergunta ao serviço só o nome: conta, convidado (com as máquinas do cofre dele) ou nada.
    ///
    /// # Errors
    ///
    /// [`Code::ConnectTooManyAttempts`] no 429, [`Code::ConnectResponseInvalid`] para resposta fora da forma e os de
    /// qualquer pedido ([`Code::NetworkFailed`], [`Code::ConnectRequestFailed`]). Serviço sem o diretório (404) é conta.
    pub async fn lookup_name(&self, service_url: &str, name: &str) -> Result<NameLookup, Error> {
        let answer = match self.post(service_url, "/v1/lookup", json!({"name": normalize_name(name)}), Vec::new()).await {
            Ok(answer) => answer,
            Err(error) if error.status() == Some(404) => return Ok(NameLookup::Account),
            Err(error) if error.status() == Some(429) => return Err(fail_with(Code::ConnectTooManyAttempts, 429)),
            Err(error) => return Err(error),
        };
        match answer.get("kind").and_then(Value::as_str) {
            Some("account") => Ok(NameLookup::Account),
            Some("none") => Ok(NameLookup::None),
            Some("guest") => {
                let hosts = answer.get("hosts").and_then(Value::as_array)
                    .and_then(|hosts| hosts.iter()
                        .map(|host| host.as_str().filter(|host| valid_hostname(host) && in_connect_domain(host)).map(str::to_owned))
                        .collect::<Option<Vec<_>>>())
                    .filter(|hosts| !hosts.is_empty());
                hosts.map(|hosts| NameLookup::Guest { hosts }).ok_or_else(|| fail(Code::ConnectResponseInvalid))
            }
            _ => Err(fail(Code::ConnectResponseInvalid)),
        }
    }

    /// Entrada pelo campo único "conta, e-mail ou usuário". A senha da convidada nunca vai ao serviço: ele só recebe o
    /// nome, e o login dela roda numa máquina de cada vez, parando na primeira que aceita.
    ///
    /// # Errors
    ///
    /// [`Code::CredentialsMismatch`] para nome desconhecido ou senha recusada (pela conta ou por todas as máquinas),
    /// [`Code::SyncTooManyAttempts`] quando o limite foi o que recusou, a primeira outra falha de máquina (rede vem
    /// antes de "não confere": a máquina fora do ar pode ser a que aceitaria) e os da busca do nome no serviço.
    pub async fn sign_in_anywhere(&self, service_url: &str, name: &str, password: &str) -> Result<SignInResult, Error> {
        let user = normalize_name(name);
        let hosts = match self.lookup_name(service_url, &user).await? {
            NameLookup::None => return Err(fail(Code::CredentialsMismatch)),
            NameLookup::Account => {
                return match self.sign_in(service_url, &user, password).await {
                    Ok(session) => Ok(SignInResult::Account(session)),
                    Err(error) if error.status() == Some(401) => Err(fail_with(Code::CredentialsMismatch, 401)),
                    Err(error) => Err(error),
                };
            }
            NameLookup::Guest { hosts } => hosts,
        };
        let mut failures = Vec::new();
        for host in hosts {
            match self.sync_sign_in(&format!("https://{host}"), &user, password).await {
                Ok(servers) => return Ok(SignInResult::Guest { host, servers }),
                Err(error) => failures.push(error),
            }
        }
        let quiet = |code: Code| matches!(code, Code::CredentialsMismatch | Code::SyncTooManyAttempts);
        if let Some(other) = failures.iter().find(|error| !quiet(error.code())) {
            return Err(other.clone());
        }
        if failures.iter().any(|error| error.code() == Code::SyncTooManyAttempts) {
            return Err(fail_with(Code::SyncTooManyAttempts, 429));
        }
        Err(fail_with(Code::CredentialsMismatch, 401))
    }

    /// `POST /v1/sessions`. `name` pode ser o nome da conta ou o e-mail confirmado; em serviço antigo, sem `name` na
    /// resposta, cai no texto normalizado enviado.
    ///
    /// # Errors
    ///
    /// Os de qualquer pedido (401 = senha recusada, com o status) e [`Code::ConnectResponseInvalid`] sem `token`.
    pub async fn sign_in(&self, service_url: &str, name: &str, password: &str) -> Result<AccountSession, Error> {
        let mut session = self.account_session(service_url, "/v1/sessions", json!({"name": name, "password": password})).await?;
        if session.name.is_none() {
            session.name = Some(normalize_name(name));
        }
        Ok(session)
    }

    /// `POST /v1/accounts`: a conta nasce e já devolve a sessão, no formato do login. Com `email`, ele nasce pendente
    /// e o serviço manda o código.
    ///
    /// # Errors
    ///
    /// Como [`Self::sign_in`]; 409 = nome já usado ou [`Code::ConnectEmailTaken`], [`Code::ConnectEmailInvalid`].
    pub async fn sign_up(&self, service_url: &str, name: &str, password: &str, email: Option<&str>) -> Result<AccountSession, Error> {
        let mut body = json!({"name": name, "password": password});
        if let Some(email) = email.filter(|email| !email.is_empty()) {
            body["email"] = json!(email);
        }
        self.account_session(service_url, "/v1/accounts", body).await
    }

    /// Manda o código de entrada e devolve o pedido, que a confirmação repete. A resposta é a mesma exista ou não a conta.
    ///
    /// # Errors
    ///
    /// [`Code::ConnectTooManyAttempts`], [`Code::ConnectEmailInvalid`], [`Code::ConnectEmailUnavailable`] e os de qualquer
    /// pedido (404 = serviço sem esta entrada, com o status).
    pub async fn request_login_code(&self, service_url: &str, email: &str) -> Result<String, Error> {
        let answer = self.post(service_url, "/v1/login/email", json!({"email": email}), Vec::new()).await
            .map_err(|error| proving(error, None))?;
        filled(&answer, "request_id").map(str::to_owned).ok_or_else(|| fail(Code::ConnectResponseInvalid))
    }

    /// # Errors
    ///
    /// [`Code::ConnectCodeMismatch`] (errado, vencido ou de outro pedido), [`Code::ConnectTooManyAttempts`] e os de qualquer pedido.
    pub async fn confirm_login_code(&self, service_url: &str, request_id: &str, email: &str, code: &str) -> Result<SignedIn, Error> {
        let body = json!({"request_id": request_id, "email": email, "code": code});
        self.signed_in(service_url, "/v1/login/email/confirm", body).await
    }

    /// O endereço do Google para abrir no navegador. `challenge` é o SHA-256, em base64url, do segredo que
    /// [`Self::finish_google_login`] mostra depois.
    ///
    /// # Errors
    ///
    /// [`Code::ConnectGoogleUnavailable`], [`Code::ConnectTooManyAttempts`], [`Code::ConnectResponseInvalid`] se o endereço não for
    /// do Google, e os de qualquer pedido.
    pub async fn start_google_login(&self, service_url: &str, challenge: &str, redirect: &str) -> Result<String, Error> {
        let body = json!({"challenge": challenge, "redirect": redirect});
        self.google_address(service_url, "/v1/login/google", body, Vec::new()).await
    }

    async fn google_address(&self, service_url: &str, path: &str, body: Value, headers: Vec<(&'static str, String)>) -> Result<String, Error> {
        let answer = self.post(service_url, path, body, headers).await.map_err(|error| proving(error, None))?;
        filled(&answer, "url").filter(|url| url.starts_with(GOOGLE_AUTHORIZE)).map(str::to_owned)
            .ok_or_else(|| fail(Code::ConnectResponseInvalid))
    }

    /// # Errors
    ///
    /// Como [`Self::confirm_login_code`].
    pub async fn finish_google_login(&self, service_url: &str, code: &str, verifier: &str) -> Result<SignedIn, Error> {
        self.signed_in(service_url, "/v1/login/google/finish", json!({"code": code, "verifier": verifier})).await
    }

    async fn signed_in(&self, service_url: &str, path: &str, body: Value) -> Result<SignedIn, Error> {
        let answer = self.post(service_url, path, body, Vec::new()).await
            .map_err(|error| proving(error, Some(Code::ConnectCodeMismatch)))?;
        match (filled(&answer, "token"), filled(&answer, "name")) {
            (Some(token), Some(name)) => Ok(SignedIn {
                session: AccountSession {
                    service_url: service_url.to_owned(), token: token.to_owned(), name: Some(name.to_owned()), device: None,
                },
                created: answer.get("created").and_then(Value::as_bool).unwrap_or(false),
            }),
            _ => Err(fail(Code::ConnectResponseInvalid)),
        }
    }

    /// Só responde a aparelho ou máquina liberada.
    ///
    /// # Errors
    ///
    /// Os de qualquer pedido e [`Code::ConnectResponseInvalid`].
    pub async fn account_settings(&self, session: &AccountSession) -> Result<AccountSettings, Error> {
        let answer = self.call(&session.service_url, "/v1/accounts/settings", Method::Get, None, auth(session)).await?;
        serde_json::from_value(answer).map_err(|_| fail(Code::ConnectResponseInvalid))
    }

    /// # Errors
    ///
    /// Como [`Self::account_settings`].
    pub async fn set_require_approval(&self, session: &AccountSession, on: bool) -> Result<AccountSettings, Error> {
        let body = json!({"require_approval": on});
        let answer = self.call(&session.service_url, "/v1/accounts/settings", Method::Put, Some(body), auth(session)).await?;
        serde_json::from_value(answer).map_err(|_| fail(Code::ConnectResponseInvalid))
    }

    /// Vincula um Google à conta de `session`, aparelho ou máquina liberada.
    ///
    /// # Errors
    ///
    /// Como [`Self::start_google_login`].
    pub async fn start_google_link(&self, session: &AccountSession, challenge: &str, redirect: &str) -> Result<String, Error> {
        let body = json!({"challenge": challenge, "redirect": redirect});
        self.google_address(&session.service_url, "/v1/accounts/google", body, auth(session)).await
    }

    /// # Errors
    ///
    /// Os de qualquer pedido (400 = pedido vencido) e [`Code::ConnectResponseInvalid`].
    pub async fn finish_google_link(&self, session: &AccountSession, code: &str, verifier: &str) -> Result<GoogleLink, Error> {
        let answer = self.post(&session.service_url, "/v1/accounts/google/finish", json!({"code": code, "verifier": verifier}), auth(session)).await?;
        serde_json::from_value(answer).map_err(|_| fail(Code::ConnectResponseInvalid))
    }

    /// # Errors
    ///
    /// Como [`Self::account_settings`].
    pub async fn unlink_google(&self, session: &AccountSession) -> Result<AccountSettings, Error> {
        let answer = self.call(&session.service_url, "/v1/accounts/google", Method::Delete, None, auth(session)).await?;
        serde_json::from_value(answer).map_err(|_| fail(Code::ConnectResponseInvalid))
    }

    /// Com a sessão da conta (ou a chave de uma máquina aprovada).
    ///
    /// # Errors
    ///
    /// Os de qualquer pedido e [`Code::ConnectResponseInvalid`] com campo fora da forma.
    pub async fn account_email(&self, session: &AccountSession) -> Result<AccountEmail, Error> {
        let answer = self.call(&session.service_url, "/v1/accounts/email", Method::Get, None, auth(session)).await?;
        let field = |key: &str| match answer.get(key) {
            Some(Value::Null) => Some(None),
            Some(Value::String(text)) if !text.is_empty() => Some(Some(text.clone())),
            _ => None,
        };
        match (field("email"), field("pending")) {
            (Some(email), Some(pending)) => Ok(AccountEmail { email, pending }),
            _ => Err(fail(Code::ConnectResponseInvalid)),
        }
    }

    /// A senha autentica, não o token: token roubado não troca o e-mail. O novo fica pendente até o código; o
    /// confirmado antigo segue valendo.
    ///
    /// # Errors
    ///
    /// [`Code::CredentialsMismatch`], [`Code::ConnectTooManyAttempts`], [`Code::ConnectEmailInvalid`],
    /// [`Code::ConnectEmailUnavailable`] e os de qualquer pedido.
    pub async fn change_email(&self, service_url: &str, name: &str, password: &str, email: &str) -> Result<(), Error> {
        let body = json!({"name": name, "password": password, "email": email});
        self.call(service_url, "/v1/accounts/email", Method::Put, Some(body), Vec::new()).await
            .map(drop).map_err(|error| proving(error, Some(Code::CredentialsMismatch)))
    }

    /// # Errors
    ///
    /// [`Code::ConnectCodeMismatch`] (errado ou vencido), [`Code::ConnectEmailTaken`] (outra conta já o confirmou),
    /// [`Code::ConnectTooManyAttempts`] e os de qualquer pedido.
    pub async fn confirm_email(&self, service_url: &str, name: &str, code: &str) -> Result<(), Error> {
        self.post(service_url, "/v1/accounts/email/confirm", json!({"name": name, "code": code}), Vec::new()).await
            .map(drop).map_err(|error| proving(error, Some(Code::ConnectCodeMismatch)))
    }

    /// `login`: nome da conta ou e-mail confirmado. A resposta é a mesma exista ou não a conta.
    ///
    /// # Errors
    ///
    /// [`Code::ConnectTooManyAttempts`], [`Code::ConnectEmailUnavailable`] e os de qualquer pedido.
    pub async fn request_password_reset(&self, service_url: &str, login: &str) -> Result<(), Error> {
        self.post(service_url, "/v1/accounts/password-reset", json!({"login": login}), Vec::new()).await
            .map(drop).map_err(|error| proving(error, None))
    }

    /// Troca a senha pelo código e já entra, como o login: devolve a sessão e o nome da conta. As outras sessões acabam.
    ///
    /// # Errors
    ///
    /// [`Code::ConnectCodeMismatch`], [`Code::ConnectTooManyAttempts`], 422 = senha fora da regra (com o status),
    /// [`Code::ConnectResponseInvalid`] sem `token` ou `name` e os de qualquer pedido.
    pub async fn confirm_password_reset(&self, service_url: &str, login: &str, code: &str, new_password: &str)
        -> Result<(AccountSession, String), Error> {
        let body = json!({"login": login, "code": code, "new_password": new_password});
        let answer = self.post(service_url, "/v1/accounts/password-reset/confirm", body, Vec::new()).await
            .map_err(|error| proving(error, Some(Code::ConnectCodeMismatch)))?;
        match (filled(&answer, "token"), filled(&answer, "name")) {
            (Some(token), Some(name)) => Ok((
                AccountSession { service_url: service_url.to_owned(), token: token.to_owned(), name: Some(name.to_owned()), device: None },
                name.to_owned(),
            )),
            _ => Err(fail(Code::ConnectResponseInvalid)),
        }
    }

    /// Registra a máquina que chama na conta. Só o servidor usa: o aparelho entra por [`Self::add_machine`].
    /// `only_new` recusa nome já usado, em vez de tomar o lugar do computador que o tem; `replaces`, o hash da chave
    /// anterior deste, prova que o nome é dele.
    ///
    /// # Errors
    ///
    /// Os de qualquer pedido, [`Code::ConnectMachineTaken`] e [`Code::ConnectResponseInvalid`] com campo faltando.
    pub async fn register_machine(&self, session: &AccountSession, name: &str, only_new: bool, replaces: Option<&str>) -> Result<MachineRegistration, Error> {
        let mut body = json!({"name": name});
        if only_new {
            body["only_new"] = json!(true);
        }
        if let Some(replaces) = replaces {
            body["replaces"] = json!(replaces);
        }
        let answer = self.post(&session.service_url, "/v1/machines", body, bearer(session)).await?;
        serde_json::from_value(answer).map_err(|_| fail(Code::ConnectResponseInvalid))
    }

    /// # Errors
    ///
    /// Os de qualquer pedido e [`Code::ConnectResponseInvalid`] com linha fora da forma.
    pub async fn list_machines(&self, session: &AccountSession) -> Result<Vec<ConnectMachine>, Error> {
        let rows = self.call(&session.service_url, "/v1/machines", Method::Get, None, bearer(session)).await?;
        let valid = |row: &Value| ["machine_id", "name", "host"].iter().all(|key| filled(row, key).is_some())
            && row.get("online").is_some_and(Value::is_boolean);
        if !rows.as_array().is_some_and(|rows| rows.iter().all(valid)) {
            return Err(fail(Code::ConnectResponseInvalid));
        }
        serde_json::from_value(rows).map_err(|_| fail(Code::ConnectResponseInvalid))
    }

    /// Registra este aparelho na conta: quem acabou de provar o e-mail entra liberado, os outros esperam a liberação de um
    /// aparelho ou PC já liberado.
    ///
    /// # Errors
    ///
    /// Os de qualquer pedido e [`Code::ConnectResponseInvalid`] sem `device_id`/`device_secret`.
    pub async fn register_device(&self, session: &AccountSession, name: &str, install_id: Option<&str>)
        -> Result<(DeviceKey, DeviceStatus), Error> {
        let mut body = json!({"name": name});
        if let Some(install_id) = install_id.filter(|id| !id.is_empty()) {
            body["install_id"] = json!(install_id);
        }
        let answer = self.post(&session.service_url, "/v1/devices", body, auth(session)).await?;
        match (filled(&answer, "device_id"), filled(&answer, "device_secret")) {
            (Some(id), Some(secret)) => Ok((
                DeviceKey { id: id.to_owned(), secret: secret.to_owned() },
                answer.get("status").cloned().and_then(|status| serde_json::from_value(status).ok()).unwrap_or(DeviceStatus::Pending),
            )),
            _ => Err(fail(Code::ConnectResponseInvalid)),
        }
    }

    /// Status deste aparelho na conta.
    ///
    /// # Errors
    ///
    /// 404 (status no erro) = pedido vencido ou desconhecido: registrar de novo. Os de qualquer pedido.
    pub async fn device_status(&self, session: &AccountSession, device: &DeviceKey) -> Result<DeviceStatus, Error> {
        let with_device = AccountSession { device: Some(device.clone()), ..session.clone() };
        let path = format!("/v1/devices/{}", segment(&device.id));
        let answer = self.call(&session.service_url, &path, Method::Get, None, auth(&with_device)).await?;
        answer.get("status").cloned().and_then(|status| serde_json::from_value(status).ok())
            .ok_or_else(|| fail(Code::ConnectResponseInvalid))
    }

    /// Aparelhos da conta; só responde a aparelho liberado.
    ///
    /// # Errors
    ///
    /// Os de qualquer pedido (o 403 traz o motivo do aparelho) e [`Code::ConnectResponseInvalid`].
    pub async fn list_account_devices(&self, session: &AccountSession) -> Result<Vec<AccountDevice>, Error> {
        let rows = self.call(&session.service_url, "/v1/devices", Method::Get, None, auth(session)).await?;
        serde_json::from_value(rows).map_err(|_| fail(Code::ConnectResponseInvalid))
    }

    /// # Errors
    ///
    /// Os de qualquer pedido.
    pub async fn approve_account_device(&self, session: &AccountSession, id: &str) -> Result<(), Error> {
        self.post(&session.service_url, &format!("/v1/devices/{}/approve", segment(id)), json!({}), auth(session)).await.map(drop)
    }

    /// Recusa o pendente ou tira o acesso do liberado, em todas as máquinas da conta.
    ///
    /// # Errors
    ///
    /// Os de qualquer pedido.
    pub async fn revoke_account_device(&self, session: &AccountSession, id: &str) -> Result<(), Error> {
        let path = format!("/v1/devices/{}", segment(id));
        self.call(&session.service_url, &path, Method::Delete, None, auth(session)).await.map(drop)
    }

    /// "Não fui eu": tira o aparelho, o que entrou no mesmo login e o que esses liberaram, e encerra as sessões deles.
    ///
    /// # Errors
    ///
    /// [`Code::ConnectSameLogin`] quando quem pede entrou no mesmo login, e os de qualquer pedido.
    pub async fn deny_account_device(&self, session: &AccountSession, id: &str) -> Result<(), Error> {
        self.post(&session.service_url, &format!("/v1/devices/{}/deny", segment(id)), json!({}), auth(session)).await.map(drop)
    }

    /// Apaga a máquina da conta: a chave dela deixa de valer e a entrada dela entre os aparelhos é revogada.
    ///
    /// # Errors
    ///
    /// Os de qualquer pedido.
    pub async fn remove_machine(&self, session: &AccountSession, id: &str) -> Result<(), Error> {
        let path = format!("/v1/machines/{}", segment(id));
        self.call(&session.service_url, &path, Method::Delete, None, auth(session)).await.map(drop)
    }

    /// Migração: a máquina pede a liberação de um aparelho da conta, e o serviço só libera com o segredo dele.
    ///
    /// # Errors
    ///
    /// Os de qualquer pedido.
    pub async fn vouch_account_device(&self, session: &AccountSession, id: &str, secret: &str) -> Result<(), Error> {
        let path = format!("/v1/devices/{}/vouch", segment(id));
        self.post(&session.service_url, &path, json!({"device_secret": secret}), auth(session)).await.map(drop)
    }

    /// Troca a lista de convidados da máquina (`session` com a chave dela) pela de `user_hashes`; vazia apaga.
    /// Devolve os hashes pedidos que já são de outra conta.
    ///
    /// # Errors
    ///
    /// Os de qualquer pedido e [`Code::ConnectResponseInvalid`] com resposta fora da forma.
    pub async fn put_guests(&self, session: &AccountSession, user_hashes: &[String]) -> Result<Vec<String>, Error> {
        #[derive(Deserialize)]
        struct Answer {
            #[serde(default)]
            taken: Vec<String>,
        }
        let body = json!({"user_hashes": user_hashes});
        let answer = self.call(&session.service_url, "/v1/guests", Method::Put, Some(body), bearer(session)).await?;
        let answer: Answer = serde_json::from_value(answer).map_err(|_| fail(Code::ConnectResponseInvalid))?;
        Ok(answer.taken.into_iter().filter(|hash| user_hashes.contains(hash)).collect())
    }

    async fn account_session(&self, service_url: &str, path: &str, body: Value) -> Result<AccountSession, Error> {
        let answer = self.post(service_url, path, body, Vec::new()).await?;
        let token = filled(&answer, "token").ok_or_else(|| fail(Code::ConnectResponseInvalid))?;
        let name = filled(&answer, "name").map(str::to_owned);
        Ok(AccountSession { service_url: service_url.to_owned(), token: token.to_owned(), name, device: None })
    }
}

/// O serviço compara em minúsculas ASCII, e conta e convidado nascem assim.
pub fn normalize_name(name: &str) -> String {
    name.trim().to_ascii_lowercase()
}

/// Nome de convidado: tem `.` ou `@`, que conta do Connect não aceita, e nenhum espaço.
pub fn valid_guest_user(user: &str) -> bool {
    user.contains(['.', '@']) && !user.chars().any(char::is_whitespace)
}

/// Código de conferência do celular: o mesmo que o celular calcula (`installCode` em `packages/core`, mesmos casos de
/// teste). Sai do SHA-256 do `install_id`, não de um pedaço dele, e a lista manda só ele, nunca o id.
/// shortcut: são 30 bits; quem tem a senha da conta e viu o código no celular ainda acha outro id com o mesmo código
/// por força bruta (~2^30 hashes). Por isso o cartão mostra também o nome e há quanto tempo o pedido chegou.
pub fn install_code(install_id: &str) -> String {
    // Sem 0/O e 1/I: a pessoa compara de olho, numa tela e na outra.
    const ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
    let digest = ring::digest::digest(&ring::digest::SHA256, install_id.as_bytes());
    let head = u32::from_be_bytes(digest.as_ref()[..4].try_into().expect("o SHA-256 tem 32 bytes")) >> 2;
    let code: String = (0..6).map(|i| ALPHABET[((head >> (25 - 5 * i)) & 31) as usize] as char).collect();
    format!("{}-{}", &code[..3], &code[3..])
}

/// Prova recusada (senha ou código) e limite com código próprio, como o `proving` do core.
fn proving(error: Error, refused: Option<Code>) -> Error {
    match (error.status(), refused) {
        (Some(401), Some(code)) => fail_with(code, 401),
        (Some(429), _) => fail_with(Code::ConnectTooManyAttempts, 429),
        _ => error,
    }
}

pub(crate) fn bearer(session: &AccountSession) -> Vec<(&'static str, String)> {
    vec![("Authorization", format!("Bearer {}", session.token))]
}

/// Bearer da conta e, com aparelho, a prova dele.
pub(crate) fn auth(session: &AccountSession) -> Vec<(&'static str, String)> {
    let mut headers = bearer(session);
    if let Some(device) = &session.device {
        headers.push(("X-Hangar-Device", device.id.clone()));
        headers.push(("X-Hangar-Device-Secret", device.secret.clone()));
    }
    headers
}

/// A senha da convidada vai às máquinas indicadas: só as abaixo do domínio do Connect, nunca um host qualquer.
fn in_connect_domain(host: &str) -> bool {
    host.strip_suffix(CONNECT_DOMAIN).is_some_and(|rest| rest.len() > 1 && rest.ends_with('.'))
}

fn valid_hostname(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    labels.len() >= 2 && labels.iter().all(|label| {
        !label.is_empty() && !label.starts_with('-') && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}
