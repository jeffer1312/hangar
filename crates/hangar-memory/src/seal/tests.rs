use super::{BASE64, Card, Envelope, Identity, LIMIT, channel};
use crate::{Error, fingerprint};
use base64::Engine as _;

struct Pair {
    desktop: Identity,
    notebook: Identity,
    first: Card,
    second: Card,
}

impl Pair {
    fn new() -> Self {
        let desktop = Identity::generate().unwrap();
        let notebook = Identity::generate().unwrap();
        let first = desktop
            .card("desktop", "note", &fingerprint(b"pasta-a"))
            .unwrap();
        let second = notebook
            .card("note", "desktop", &fingerprint(b"pasta-b"))
            .unwrap();
        Self {
            desktop,
            notebook,
            first,
            second,
        }
    }
}

#[test]
fn exchanged_cards_bind_both_projects_and_keep_the_mailbox_secret() {
    let Pair {
        desktop,
        notebook,
        first,
        second,
    } = Pair::new();
    let first = Card::decode(&first.encode().unwrap()).unwrap();
    let second = Card::decode(&second.encode().unwrap()).unwrap();
    assert_ne!(first.scope(), second.scope());
    assert_eq!(first.machine(), second.peer());
    desktop.verify_local(&first).unwrap();
    assert!(matches!(notebook.verify_local(&first), Err(Error::Invalid)));

    let mailbox = desktop.mailbox(&first, &second).unwrap();
    assert_eq!(mailbox, notebook.mailbox(&second, &first).unwrap());
    assert_eq!(mailbox.len(), 64);
    let note = "Decisão reservada à equipe de integração";
    let sealed = desktop
        .seal(&first, &second, "batch", note.as_bytes())
        .unwrap();
    assert_eq!(sealed.channel, channel(&second, &first).unwrap());
    let wire = serde_json::to_string(&sealed).unwrap();
    for private in [first.scope(), second.scope(), note, &mailbox] {
        assert!(!wire.contains(private));
    }
    let envelope: Envelope = serde_json::from_str(&wire).unwrap();
    assert_eq!(
        notebook.open(&second, &first, "batch", &envelope).unwrap(),
        note.as_bytes()
    );
}

#[test]
fn reauthorization_on_either_side_changes_the_channel_and_invalidates_old_messages() {
    let Pair {
        desktop,
        notebook,
        first,
        second,
    } = Pair::new();
    let old = desktop.seal(&first, &second, "batch", b"before").unwrap();
    let fresh = notebook
        .card(second.machine(), second.peer(), second.scope())
        .unwrap();
    assert_ne!(second.fingerprint(), fresh.fingerprint());
    assert_ne!(channel(&first, &fresh).unwrap(), old.channel);
    assert_ne!(
        desktop.mailbox(&first, &fresh).unwrap(),
        desktop.mailbox(&first, &second).unwrap()
    );
    assert!(matches!(
        notebook.open(&fresh, &first, "batch", &old),
        Err(Error::Invalid)
    ));
    let other = desktop
        .card("desktop", "note", &fingerprint(b"outro"))
        .unwrap();
    assert!(matches!(
        notebook.open(&second, &other, "batch", &old),
        Err(Error::Invalid)
    ));
}

#[test]
fn authentication_covers_sender_direction_purpose_nonce_and_ciphertext() {
    let Pair {
        desktop,
        notebook,
        first,
        second,
    } = Pair::new();
    let receipt = notebook
        .seal(&second, &first, "receipt", b"aplicado")
        .unwrap();
    assert_eq!(
        desktop.open(&first, &second, "receipt", &receipt).unwrap(),
        b"aplicado"
    );
    assert!(matches!(
        notebook.open(&second, &first, "receipt", &receipt),
        Err(Error::Invalid)
    ));
    assert!(matches!(
        desktop.open(&first, &second, "batch", &receipt),
        Err(Error::Invalid)
    ));
    let mut disguised = receipt.clone();
    disguised.purpose = "batch".into();
    assert!(matches!(
        desktop.open(&first, &second, "batch", &disguised),
        Err(Error::Invalid)
    ));
    let mut other_nonce = receipt.clone();
    other_nonce.nonce[0] ^= 1;
    let mut altered = receipt.clone();
    let mut data = BASE64.decode(&altered.ciphertext).unwrap();
    data[0] ^= 1;
    altered.ciphertext = BASE64.encode(data);
    let mut forged = receipt;
    forged.signature = BASE64.encode([0; 64]);
    for envelope in [altered, other_nonce, forged] {
        assert!(matches!(
            desktop.open(&first, &second, "receipt", &envelope),
            Err(Error::Invalid)
        ));
    }
}

#[test]
fn changing_a_card_or_substituting_another_machine_does_not_authorize_the_pair() {
    let Pair {
        desktop,
        notebook,
        first,
        second,
    } = Pair::new();
    let mut changed = serde_json::to_value(&first).unwrap();
    changed["binding"]["scope"] = fingerprint(b"outro").into();
    let tampered = BASE64.encode(serde_json::to_vec(&changed).unwrap());
    assert!(matches!(Card::decode(&tampered), Err(Error::Invalid)));
    let from_disk: Card = serde_json::from_value(changed).unwrap();
    assert!(matches!(channel(&from_disk, &second), Err(Error::Invalid)));
    let third = notebook.card("note", "outra", second.scope()).unwrap();
    assert!(matches!(channel(&first, &third), Err(Error::Invalid)));
    let clone = desktop.card("note", "desktop", second.scope()).unwrap();
    assert!(matches!(channel(&first, &clone), Err(Error::Invalid)));
}

#[test]
fn the_largest_supported_payload_fits_in_the_peer_transport() {
    let Pair {
        desktop,
        notebook,
        first,
        second,
    } = Pair::new();
    let mut data = vec![b'a'; LIMIT];
    let envelope = desktop.seal(&first, &second, "batch", &data).unwrap();
    assert!(serde_json::to_vec(&envelope).unwrap().len() < 512 * 1024);
    assert_eq!(
        notebook.open(&second, &first, "batch", &envelope).unwrap(),
        data
    );
    data.push(b'b');
    assert!(matches!(
        desktop.seal(&first, &second, "batch", &data),
        Err(Error::Invalid)
    ));
}
