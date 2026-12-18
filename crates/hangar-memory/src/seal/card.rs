use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

use base64::Engine as _;
use ring::signature::KeyPair;
use serde::{Deserialize, Serialize};
use x25519_dalek::{PublicKey, StaticSecret};

use hangar_core::ids::valid_config_name;

use super::{BASE64, Identity, VERSION, decode, json, random, verify};
use crate::{Error, fingerprint};

/// A autorização do dono fixa este cartão inteiro, inclusive projeto e geração.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Card {
    binding: Binding,
    signature: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    version: u8,
    machine: String,
    peer: String,
    scope: String,
    generation: String,
    signing: String,
    exchange: String,
}

impl Card {
    /// Interpreta o cartão recebido pelo dono antes de autorizar a máquina.
    ///
    /// # Errors
    /// Retorna [`Error::Invalid`] se o formato ou a assinatura não conferirem.
    pub fn decode(code: &str) -> Result<Self, Error> {
        if code.len() > 1024 {
            return Err(Error::Invalid);
        }
        let raw = BASE64.decode(code).map_err(|_| Error::Invalid)?;
        let card: Self = serde_json::from_slice(&raw).map_err(|_| Error::Invalid)?;
        card.verify()?;
        Ok(card)
    }

    /// # Errors
    /// Retorna [`Error::Invalid`] se o cartão persistido for inválido.
    pub fn encode(&self) -> Result<String, Error> {
        self.verify()?;
        Ok(BASE64.encode(json(self)?))
    }

    pub fn machine(&self) -> &str {
        &self.binding.machine
    }

    pub fn peer(&self) -> &str {
        &self.binding.peer
    }

    pub fn scope(&self) -> &str {
        &self.binding.scope
    }

    /// Identifica um cartão específico, inclusive a geração de autorização.
    pub fn fingerprint(&self) -> String {
        fingerprint(self.signature.as_bytes())
    }

    pub(super) fn signing_key(&self) -> Result<[u8; 32], Error> {
        decode(&self.binding.signing)
    }

    pub(super) fn exchange_key(&self) -> Result<[u8; 32], Error> {
        decode(&self.binding.exchange)
    }

    /// A replicação confere os mesmos cartões em cada vínculo a cada volta: o cartão idêntico a um
    /// já conferido não repete a assinatura.
    fn verify(&self) -> Result<(), Error> {
        if VERIFIED.lock().unwrap_or_else(|e| e.into_inner()).contains(self) {
            return Ok(());
        }
        self.check()?;
        let mut verified = VERIFIED.lock().unwrap_or_else(|e| e.into_inner());
        if verified.len() >= VERIFIED_LIMIT {
            verified.clear();
        }
        verified.insert(self.clone());
        Ok(())
    }

    fn check(&self) -> Result<(), Error> {
        if self.binding.version != VERSION
            || self.machine() == self.peer()
            || !valid_config_name(self.machine())
            || !valid_config_name(self.peer())
            || self.scope().len() != 64
            || !self
                .scope()
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err(Error::Invalid);
        }
        decode::<32>(&self.binding.generation)?;
        self.exchange_key()?;
        verify(
            &self.signing_key()?,
            &self.binding.message()?,
            &self.signature,
        )
    }
}

static VERIFIED: LazyLock<Mutex<HashSet<Card>>> = LazyLock::new(Default::default);
const VERIFIED_LIMIT: usize = 4096;

impl Binding {
    fn message(&self) -> Result<Vec<u8>, Error> {
        json(&("hangar-memory-card", self))
    }
}

impl Identity {
    /// Cria um cartão público para uma única máquina e um único escopo.
    ///
    /// # Errors
    /// Retorna [`Error::Invalid`] para identificadores inválidos e
    /// [`Error::Unavailable`] sem aleatoriedade do sistema.
    pub fn card(&self, machine: &str, peer: &str, scope: &str) -> Result<Card, Error> {
        let generation = random()?;
        let secret = self.exchange(&generation)?;
        let signer = self.signer()?;
        let binding = Binding {
            version: VERSION,
            machine: machine.to_owned(),
            peer: peer.to_owned(),
            scope: scope.to_owned(),
            generation: BASE64.encode(generation),
            signing: BASE64.encode(signer.public_key().as_ref()),
            exchange: BASE64.encode(PublicKey::from(&secret).as_bytes()),
        };
        let signature = BASE64.encode(signer.sign(&binding.message()?).as_ref());
        let card = Card { binding, signature };
        card.verify()?;
        Ok(card)
    }

    /// Verifica o cartão local contra a chave atual antes de reaproveitar um vínculo.
    ///
    /// # Errors
    /// Retorna [`Error::Invalid`] se o cartão for de outra identidade ou tiver sido alterado.
    pub fn verify_local(&self, local: &Card) -> Result<(), Error> {
        local.verify()?;
        self.local_secret(local)?;
        Ok(())
    }

    pub(super) fn local_secret(&self, local: &Card) -> Result<StaticSecret, Error> {
        let secret = self.exchange(&decode(&local.binding.generation)?)?;
        if self.signer()?.public_key().as_ref() != local.signing_key()?
            || PublicKey::from(&secret).as_bytes() != &local.exchange_key()?
        {
            return Err(Error::Invalid);
        }
        Ok(secret)
    }
}

/// Identificador público compartilhado pelas duas pontas do vínculo.
/// Projetos em pastas diferentes podem ter identificadores de escopo distintos.
///
/// # Errors
/// Retorna [`Error::Invalid`] se os cartões não forem autênticos e recíprocos.
pub fn channel(local: &Card, remote: &Card) -> Result<String, Error> {
    local.verify()?;
    remote.verify()?;
    if local.machine() != remote.peer()
        || local.peer() != remote.machine()
        || local.binding.signing == remote.binding.signing
    {
        return Err(Error::Invalid);
    }
    let mut cards = [local, remote];
    cards.sort_unstable_by(|left, right| left.machine().cmp(right.machine()));
    Ok(fingerprint(&json(&(
        "hangar-memory-channel",
        VERSION,
        cards,
    ))?))
}

#[cfg(test)]
mod tests {
    use super::{BASE64, Identity, fingerprint};
    use crate::Error;
    use base64::Engine as _;

    #[test]
    fn a_signed_low_order_exchange_key_cannot_create_a_mailbox() {
        let first = Identity::generate().unwrap();
        let second = Identity::generate().unwrap();
        let local = first.card("a", "b", &fingerprint(b"local")).unwrap();
        let mut remote = second.card("b", "a", &fingerprint(b"remote")).unwrap();
        remote.binding.exchange = BASE64.encode([0; 32]);
        remote.signature = BASE64.encode(
            second
                .signer()
                .unwrap()
                .sign(&remote.binding.message().unwrap())
                .as_ref(),
        );
        remote.verify().unwrap();
        assert!(matches!(
            first.mailbox(&local, &remote),
            Err(Error::Invalid)
        ));
    }

    #[test]
    fn a_card_changed_after_it_was_verified_is_refused() {
        let identity = Identity::generate().unwrap();
        let card = identity.card("a", "b", &fingerprint(b"scope")).unwrap();
        card.verify().unwrap();
        let mut changed = card.clone();
        changed.binding.peer = "c".into();
        assert!(matches!(changed.verify(), Err(Error::Invalid)));
        card.verify().unwrap();
    }
}
