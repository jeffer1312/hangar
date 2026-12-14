//! Cartões públicos trocados pelo dono e envelopes autenticados entre dois projetos.
//! O cartão fixa a chave da outra máquina. O depósito só recebe o envelope cifrado.

mod card;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as BASE64};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hkdf;
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ED25519, Ed25519KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

use hangar_core::ids::valid_config_name;
use hangar_vault_keys::Key;

use crate::{Error, fingerprint};

pub use card::{Card, channel};

const VERSION: u8 = 1;
const LIMIT: usize = 192 * 1024;
const DOMAIN: &[u8] = b"hangar-memory-sync-v1";

/// A semente do chaveiro não entra no estado serializável dos vínculos.
#[derive(Clone)]
pub struct Identity(Key);

/// O intermediário pode rotear o conteúdo sem acessar o texto nem as chaves.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    version: u8,
    pub channel: String,
    pub purpose: String,
    nonce: [u8; 12],
    ciphertext: String,
    signature: String,
}

impl Identity {
    /// Só a primeira autorização explícita sem vínculos prévios permite gerar a chave.
    ///
    /// # Errors
    /// Retorna [`Error::Unavailable`] se o chaveiro falhar ou a identidade tiver sido perdida.
    pub async fn load(allow_create: bool) -> Result<Self, Error> {
        hangar_vault_keys::memory_key(allow_create)
            .await
            .map(Self)
            .map_err(|_| Error::Unavailable)
    }

    /// Identidade transitória para simular máquinas independentes sem usar o chaveiro.
    ///
    /// # Errors
    /// Retorna [`Error::Unavailable`] sem aleatoriedade do sistema.
    pub fn generate() -> Result<Self, Error> {
        let mut seed = Zeroizing::new([0; 32]);
        SystemRandom::new()
            .fill(&mut seed[..])
            .map_err(|_| Error::Unavailable)?;
        Ok(Self(seed))
    }

    /// Capacidade de acesso ao depósito. Cada nova autorização tem uma caixa distinta.
    ///
    /// # Errors
    /// Retorna [`Error::Invalid`] se os cartões ou a identidade local não conferirem.
    pub fn mailbox(&self, local: &Card, remote: &Card) -> Result<String, Error> {
        let channel = channel(local, remote)?;
        let key = self.pair_key(local, remote, &json(&("mailbox", channel))?)?;
        Ok(fingerprint(&key[..]))
    }

    /// Cifra e assina o conteúdo, vinculando-o ao canal, sentido e finalidade.
    ///
    /// # Errors
    /// Retorna [`Error::Invalid`] para vínculo, finalidade ou tamanho inválido e
    /// [`Error::Unavailable`] se o sistema não fornecer aleatoriedade.
    pub fn seal(
        &self,
        local: &Card,
        remote: &Card,
        purpose: &str,
        bytes: &[u8],
    ) -> Result<Envelope, Error> {
        if bytes.len() > LIMIT || !valid_config_name(purpose) {
            return Err(Error::Invalid);
        }
        let mut envelope = Envelope {
            version: VERSION,
            channel: channel(local, remote)?,
            purpose: purpose.to_owned(),
            nonce: random()?,
            ciphertext: String::new(),
            signature: String::new(),
        };
        let context = envelope.context(local, remote)?;
        let key = self.pair_key(local, remote, &context)?;
        let mut buffer = Zeroizing::new(bytes.to_vec());
        cipher(&key)?
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(envelope.nonce),
                Aad::from(&context),
                &mut *buffer,
            )
            .map_err(|_| Error::Invalid)?;
        envelope.ciphertext = BASE64.encode(&buffer[..]);
        envelope.signature =
            BASE64.encode(self.signer()?.sign(&signed(&context, &buffer)).as_ref());
        Ok(envelope)
    }

    /// O chamador ainda precisa conferir a sequência do lote ou o desafio do recibo.
    ///
    /// # Errors
    /// Retorna [`Error::Invalid`] para par, chave, remetente, finalidade ou conteúdo inválido.
    pub fn open(
        &self,
        local: &Card,
        remote: &Card,
        purpose: &str,
        envelope: &Envelope,
    ) -> Result<Vec<u8>, Error> {
        if envelope.version != VERSION
            || !valid_config_name(purpose)
            || envelope.purpose != purpose
            || envelope.channel != channel(local, remote)?
            || envelope.ciphertext.len() > (LIMIT + AES_256_GCM.tag_len()).div_ceil(3) * 4
        {
            return Err(Error::Invalid);
        }
        let context = envelope.context(remote, local)?;
        let mut buffer = BASE64
            .decode(&envelope.ciphertext)
            .map_err(|_| Error::Invalid)?;
        if buffer.len() > LIMIT + AES_256_GCM.tag_len() {
            return Err(Error::Invalid);
        }
        verify(
            &remote.signing_key()?,
            &signed(&context, &buffer),
            &envelope.signature,
        )?;
        let key = self.pair_key(local, remote, &context)?;
        let length = cipher(&key)?
            .open_in_place(
                Nonce::assume_unique_for_key(envelope.nonce),
                Aad::from(&context),
                &mut buffer,
            )
            .map_err(|_| Error::Invalid)?
            .len();
        buffer.truncate(length);
        Ok(buffer)
    }

    fn pair_key(&self, local: &Card, remote: &Card, context: &[u8]) -> Result<Key, Error> {
        let secret = self.local_secret(local)?;
        let shared = secret.diffie_hellman(&PublicKey::from(remote.exchange_key()?));
        if !shared.was_contributory() {
            return Err(Error::Invalid);
        }
        derive(shared.as_bytes(), context)
    }

    fn signer(&self) -> Result<Ed25519KeyPair, Error> {
        let seed = derive(&self.0[..], b"ed25519")?;
        Ed25519KeyPair::from_seed_unchecked(&seed[..]).map_err(|_| Error::Invalid)
    }

    fn exchange(&self, generation: &[u8; 32]) -> Result<StaticSecret, Error> {
        let key = derive(&self.0[..], &json(&("x25519", generation))?)?;
        Ok(StaticSecret::from(*key))
    }
}

impl Envelope {
    // Os IDs autenticados não precisam circular em claro.
    fn context(&self, sender: &Card, recipient: &Card) -> Result<Vec<u8>, Error> {
        json(&(
            "envelope",
            self.version,
            &self.channel,
            sender.machine(),
            recipient.machine(),
            &self.purpose,
            self.nonce,
        ))
    }
}

fn cipher(key: &Key) -> Result<LessSafeKey, Error> {
    UnboundKey::new(&AES_256_GCM, &key[..])
        .map(LessSafeKey::new)
        .map_err(|_| Error::Invalid)
}

fn signed(context: &[u8], ciphertext: &[u8]) -> Vec<u8> {
    // O primeiro campo tem tamanho fixo, independentemente dos nomes das máquinas.
    let digest = ring::digest::digest(&ring::digest::SHA256, context);
    [digest.as_ref(), ciphertext].concat()
}

fn derive(secret: &[u8], context: &[u8]) -> Result<Key, Error> {
    let root = hkdf::Salt::new(hkdf::HKDF_SHA256, DOMAIN).extract(secret);
    let mut key = Zeroizing::new([0; 32]);
    root.expand(&[context], hkdf::HKDF_SHA256)
        .and_then(|okm| okm.fill(&mut key[..]))
        .map_err(|_| Error::Invalid)?;
    Ok(key)
}

fn verify(public: &[u8; 32], message: &[u8], signature: &str) -> Result<(), Error> {
    let signature = decode::<64>(signature)?;
    UnparsedPublicKey::new(&ED25519, public)
        .verify(message, &signature)
        .map_err(|_| Error::Invalid)
}

fn decode<const N: usize>(input: &str) -> Result<[u8; N], Error> {
    if input.len() != (N * 4).div_ceil(3) {
        return Err(Error::Invalid);
    }
    BASE64
        .decode(input)
        .map_err(|_| Error::Invalid)?
        .try_into()
        .map_err(|_| Error::Invalid)
}

fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| Error::Unavailable)?;
    Ok(bytes)
}

fn json<T: Serialize>(value: &T) -> Result<Vec<u8>, Error> {
    serde_json::to_vec(value).map_err(|_| Error::Invalid)
}

#[cfg(test)]
mod tests;
