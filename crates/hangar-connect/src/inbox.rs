//! Avisos de webhook guardados no serviço: a chave desta máquina, a cifra que só ela abre e as chamadas da caixa.
//! O serviço nunca vê o segredo da assinatura nem guarda o aviso em claro.
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ring::aead::{AES_256_GCM, Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use ring::hkdf::{HKDF_SHA256, Salt};
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use x25519_dalek::{PublicKey, StaticSecret};

use hangar_connect_client::{AccountSession, Code, ConnectClient, Error, InboxHook, InboxPage, ReqwestTransport};
use hangar_vault_keys::KeyError;

use super::state::{Linked, inbox_client, machine_session};

/// Quanto o serviço segura a resposta sem aviso novo.
const WAIT_SECONDS: u8 = 25;
const TIMEOUT: Duration = Duration::from_secs(60);
const CALL_TIMEOUT: Duration = Duration::from_secs(15);
const PUBLIC_LEN: usize = 32;
const NONCE_LEN: usize = 12;

/// O conteúdo de um aviso, depois de aberto.
#[derive(Debug, PartialEq)]
pub struct Opened {
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// As duas chaves que saem da semente do chaveiro: a que abre os avisos e a que cifra os segredos no disco.
#[derive(Clone)]
pub struct HookKeys {
    private: StaticSecret,
    local: [u8; 32],
}

fn derive(salt: &[u8], secret: &[u8], info: &[u8]) -> Option<[u8; 32]> {
    let mut key = [0u8; 32];
    Salt::new(HKDF_SHA256, salt).extract(secret).expand(&[info], HKDF_SHA256).ok()?.fill(&mut key).ok()?;
    Some(key)
}

impl HookKeys {
    /// `allow_create`: só quando nenhum endereço gravado depende de uma semente anterior, ou a pessoa pediu a troca.
    ///
    /// # Errors
    ///
    /// `keyring_locked`, `keyring_lost`, `keyring_unsupported` ou `keyring_unavailable`.
    pub async fn load(allow_create: bool) -> Result<Self, &'static str> {
        let seed = hangar_vault_keys::webhook_key(allow_create).await.map_err(|error| match error {
            KeyError::Locked => "keyring_locked",
            KeyError::Absent | KeyError::Lost => "keyring_lost",
            KeyError::Unsupported => "keyring_unsupported",
            KeyError::Bus => "keyring_unavailable",
        })?;
        Self::from_seed(&seed).ok_or("keyring_unavailable")
    }

    pub fn from_seed(seed: &[u8; 32]) -> Option<Self> {
        Some(Self { private: derive(&[], seed, b"hangar-hook-inbox-v1")?.into(), local: derive(&[], seed, b"hangar-hook-secret-v1")? })
    }

    pub fn public_key(&self) -> String {
        STANDARD.encode(PublicKey::from(&self.private).as_bytes())
    }

    /// `None`: não foi cifrado para esta chave e este endereço, ou veio fora da forma.
    pub fn open(&self, hook_id: &str, sealed: &str) -> Option<Opened> {
        #[derive(Deserialize)]
        struct Text {
            query: String,
            headers: Vec<(String, String)>,
            body: String,
        }
        let sealed = STANDARD.decode(sealed).ok()?;
        let (ephemeral, ciphertext) = sealed.split_at_checked(PUBLIC_LEN)?;
        let peer = PublicKey::from(<[u8; PUBLIC_LEN]>::try_from(ephemeral).ok()?);
        let shared = self.private.diffie_hellman(&peer);
        let salt = [ephemeral, PublicKey::from(&self.private).as_bytes()].concat();
        let key = derive(&salt, shared.as_bytes(), b"hangar-hook-v1")?;
        // Chave de uso único: o nonce fixo é do contrato com o serviço.
        let nonce = Nonce::assume_unique_for_key([0; NONCE_LEN]);
        let key = LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, &key).ok()?);
        let mut text = ciphertext.to_vec();
        let text: Text = serde_json::from_slice(key.open_in_place(nonce, Aad::from(hook_id.as_bytes()), &mut text).ok()?).ok()?;
        Some(Opened { query: text.query, headers: text.headers, body: STANDARD.decode(text.body).ok()? })
    }

    fn local_key(&self) -> Option<LessSafeKey> {
        Some(LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &self.local).ok()?))
    }

    /// Cifra o segredo da assinatura para o SQLite das tarefas.
    pub fn seal_secret(&self, secret: &[u8]) -> Option<Vec<u8>> {
        let mut nonce = [0u8; NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).ok()?;
        let mut text = secret.to_vec();
        self.local_key()?.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut text).ok()?;
        Some([&nonce[..], &text].concat())
    }

    pub fn open_secret(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        let (nonce, text) = sealed.split_at_checked(NONCE_LEN)?;
        let mut text = text.to_vec();
        Some(self.local_key()?.open_in_place(Nonce::try_assume_unique_for_key(nonce).ok()?, Aad::empty(), &mut text).ok()?.to_vec())
    }
}

/// Por que o serviço não atendeu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// O serviço é anterior à caixa de avisos.
    Unsupported,
    /// Esta máquina ainda espera liberação na conta.
    Pending,
    /// A conta não reconhece mais esta máquina.
    Refused,
    /// O endereço já é de outra tarefa ou de outra máquina.
    AddressTaken,
    Quota,
    Busy,
    Unreachable,
    Failed,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match (error.status(), error.code()) {
            (_, Code::ConnectHookQuota) => Self::Quota,
            (_, Code::ConnectDevicePending) => Self::Pending,
            (Some(401 | 403), _) => Self::Refused,
            (Some(404), _) if !error.from_service() => Self::Unsupported,
            (Some(409), _) => Self::AddressTaken,
            (Some(429), _) => Self::Busy,
            (None, Code::NetworkFailed) => Self::Unreachable,
            _ => Self::Failed,
        }
    }
}

/// A caixa desta máquina no serviço.
pub struct Inbox {
    session: AccountSession,
    client: ConnectClient<ReqwestTransport>,
    waiting: ConnectClient<ReqwestTransport>,
}

impl Inbox {
    /// `None`: ligação gravada fora da forma ou TLS indisponível.
    pub fn new(linked: &Linked) -> Option<Self> {
        Some(Self { session: machine_session(linked).ok()?, client: inbox_client(CALL_TIMEOUT)?, waiting: inbox_client(TIMEOUT)? })
    }

    pub fn url(&self, token: &str) -> String {
        format!("{}/v1/hooks/{token}", self.session.service_url)
    }

    pub async fn put(&self, id: &str, token_hash: &str, keys: &HookKeys) -> Result<(), Failure> {
        Ok(self.client.put_inbox_hook(&self.session, id, token_hash, &keys.public_key()).await?)
    }

    pub async fn delete(&self, id: &str) -> Result<(), Failure> {
        Ok(self.client.delete_inbox_hook(&self.session, id).await?)
    }

    pub async fn hooks(&self) -> Result<Vec<InboxHook>, Failure> {
        Ok(self.client.inbox_hooks(&self.session).await?)
    }

    /// Espera até chegar um aviso ou o serviço soltar a resposta vazia.
    pub async fn next(&self) -> Result<InboxPage, Failure> {
        Ok(self.waiting.inbox_deliveries(&self.session, WAIT_SECONDS).await?)
    }

    pub async fn ack(&self, ids: &[i64]) -> Result<(), Failure> {
        Ok(self.client.ack_inbox_deliveries(&self.session, ids).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O mesmo vetor está nos testes do serviço: os dois lados provam a mesma cifra.
    #[test]
    fn the_shared_vector_opens_only_with_its_key_and_its_address() {
        let vector: serde_json::Value = serde_json::from_str(include_str!("../fixtures/hook-sealed-vector.json")).unwrap();
        let field = |name: &str| vector[name].as_str().unwrap();
        let private: [u8; 32] = STANDARD.decode(field("machine_private_key")).unwrap().try_into().unwrap();
        let keys = HookKeys { private: private.into(), local: [0; 32] };
        assert_eq!(keys.public_key(), field("machine_public_key"));
        let opened = keys.open(field("hook_id"), field("sealed")).unwrap();
        assert_eq!(opened.query, "a=1&b=2");
        assert_eq!(opened.headers.iter().filter(|(name, _)| name == "x-tag").count(), 2);
        assert!(opened.body.ends_with(&[0x00, 0xff]));
        assert_eq!(keys.open("outro", field("sealed")), None);
        assert_eq!(HookKeys::from_seed(&[1; 32]).unwrap().open(field("hook_id"), field("sealed")), None);
        assert_eq!(keys.open(field("hook_id"), "AAAA"), None);
    }

    #[test]
    fn a_secret_on_disk_opens_only_with_the_seed_that_sealed_it() {
        let keys = HookKeys::from_seed(&[1; 32]).unwrap();
        let sealed = keys.seal_secret(b"segredo").unwrap();
        assert!(!sealed.windows(7).any(|window| window == b"segredo"));
        assert_eq!(keys.open_secret(&sealed).as_deref(), Some(&b"segredo"[..]));
        assert_eq!(HookKeys::from_seed(&[2; 32]).unwrap().open_secret(&sealed), None);
    }

    #[test]
    fn a_404_without_the_service_body_is_an_old_service() {
        assert_eq!(Failure::from(Error::new(Code::ConnectRequestFailed, Some(404))), Failure::Unsupported);
        assert_eq!(Failure::from(Error::new(Code::ConnectDevicePending, Some(403))), Failure::Pending);
        assert_eq!(Failure::from(Error::new(Code::ConnectDeviceRevoked, Some(403))), Failure::Refused);
        assert_eq!(Failure::from(Error::new(Code::ConnectRequestFailed, Some(409))), Failure::AddressTaken);
        assert_eq!(Failure::from(Error::network("fora")), Failure::Unreachable);
    }
}
