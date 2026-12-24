use serde_json::json;

use super::*;

const MEMBER: &str = "https://notebook--guest.ana.hangar.dev.br";
const AUTHORITY: &str = "https://desktop--guest.bia.hangar.dev.br";

fn directory_for(account: &str, address: &str) -> Directory {
    Directory {
        account: account.to_owned(),
        org: "empresa".to_owned(),
        address: address.to_owned(),
        members: vec!["ana".into(), "bia".into()],
        memberships: [
            ("ana".into(), "1".repeat(64)),
            ("bia".into(), "2".repeat(64)),
        ]
        .into(),
    }
}

fn sample() -> (Exchange, Zeroizing<String>) {
    let secret = Zeroizing::new("9".repeat(64));
    let message = Exchange {
        account: "ana".into(),
        org: "empresa".into(),
        origin: MEMBER.into(),
        destination: AUTHORITY.into(),
        project: "a".repeat(64),
        request: json!({"op":"search","query":"decisão"}),
        membership: membership(&directory_for("ana", MEMBER), "ana", "bia", &"b".repeat(64))
            .unwrap(),
        id: "b".repeat(64),
        challenge: "c".repeat(64),
        commitment: sha256_hex(secret.as_bytes()),
    };
    (message, secret)
}

#[test]
fn only_the_exact_connect_guest_host_matches_the_account() {
    assert!(valid_address(MEMBER, "ana"));
    assert!(!valid_address(
        "https://pc--guest.ana--teste.hangar.dev.br",
        "ana--teste"
    ));
    assert!(!valid_address(MEMBER, "bia"));
    for address in [
        "http://notebook--guest.ana.hangar.dev.br",
        "https://notebook.ana.hangar.dev.br",
        "https://notebook--guest.ana.hangar.dev.br:443",
        "https://notebook--guest.ana.hangar.dev.br/",
        "https://notebook--guest.ana.hangar.dev.br.example.org",
        "https://user@notebook--guest.ana.hangar.dev.br",
        "https://pc--guest.outra.ana.hangar.dev.br",
        "https://notebook--guest.ana.hangar.dev.br#outro",
        "https://notebook--guest.ana.hangar.dev.br?query",
        "https://notebook--guest.ana.hangar.dev.br@outro.net",
    ] {
        assert!(!valid_address(address, "ana"), "{address}");
    }
}

#[tokio::test(start_paused = true)]
async fn only_authorized_destination_can_consume_a_matching_intent_once() {
    let temp = tempfile::tempdir().unwrap();
    let st = Arc::new(crate::memory::tests::state(temp.path()));
    let origin = directory_for("ana", MEMBER);
    let local = Arc::downgrade(&st);
    st.team_transport.mock(origin.clone(), move |_, _, raw| {
        let server = local.upgrade().unwrap();
        Box::pin(async move {
            for field in [
                "request",
                "org",
                "project",
                "origin",
                "destination",
                "challenge",
                "commitment",
                "membership",
            ] {
                let mut altered = raw.clone();
                altered[field] = json!("alterado");
                let input: Exchange = serde_json::from_value(altered).unwrap();
                let challenge = serde_json::to_value(input.challenge().unwrap()).unwrap();
                assert!(proof(&server, challenge).await.is_err());
            }
            let input: Exchange = serde_json::from_value(raw).unwrap();
            let request = serde_json::to_value(input.challenge().unwrap()).unwrap();
            assert!(!request.to_string().contains("decisão"));
            let answer = proof(&server, request.clone()).await.unwrap();
            assert_eq!(
                input.commitment,
                sha256_hex(answer["secret"].as_str().unwrap().as_bytes())
            );
            assert!(proof(&server, request).await.is_err());
            Ok(json!({"confirmed":true}))
        })
    });
    let verified = call(
        &st,
        &origin,
        AUTHORITY,
        &"e".repeat(64),
        json!({"op":"search","query":"decisão"}),
    )
    .await
    .unwrap();
    assert_eq!(verified["confirmed"], true);
}

#[tokio::test(start_paused = true)]
async fn expired_cancelled_or_unregistered_intents_never_return_a_proof() {
    let temp = tempfile::tempdir().unwrap();
    let st = Arc::new(crate::memory::tests::state(temp.path()));
    let origin = directory_for("ana", MEMBER);
    let (other, _) = sample();
    assert!(
        proof(
            &st,
            serde_json::to_value(other.challenge().unwrap()).unwrap()
        )
        .await
        .is_err()
    );
    for cancelled in [true, false] {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        st.team_transport.mock(origin.clone(), move |_, _, raw| {
            let input: Exchange = serde_json::from_value(raw).unwrap();
            tx.send(serde_json::to_value(input.challenge().unwrap()).unwrap())
                .unwrap();
            Box::pin(std::future::pending())
        });
        let request = call(&st, &origin, AUTHORITY, &other.project, json!({}));
        let mut request = Box::pin(request);
        let challenge = tokio::select! {
            data=rx.recv()=>data.unwrap(),
            _=&mut request=>panic!("pedido encerrado sem receber a prova"),
        };
        if cancelled {
            drop(request);
        } else {
            tokio::time::advance(LIFETIME).await;
        }
        assert!(proof(&st, challenge).await.is_err());
    }
}

#[test]
fn authority_must_own_the_destination_and_still_see_the_member() {
    let (request, _) = sample();
    let mut local = directory_for("bia", AUTHORITY);
    request.check(&local).unwrap();
    local.account = "ana".to_owned();
    assert!(request.check(&local).is_err());
    local.account = "bia".to_owned();
    local.members.retain(|account| account != "ana");
    assert!(request.check(&local).is_err());
    local.members.push("ana".into());
    local.memberships.insert("ana".into(), "3".repeat(64));
    assert!(request.check(&local).is_err());
    assert!(
        !serde_json::to_string(&request)
            .unwrap()
            .contains(&"1".repeat(64))
    );
}

#[test]
fn remote_errors_have_no_arbitrary_message_or_body() {
    let error = |status| {
        peer_error(PeerError::Refused {
            status,
            detail: json!("detalhe remoto"),
        })
    };
    assert!(matches!(error(409), Error::Conflict));
    assert!(matches!(error(403), Error::UnknownProject));
    assert!(matches!(error(503), Error::Unavailable));
    assert!(matches!(error(422), Error::Invalid));
}

#[tokio::test]
async fn missing_callback_oversized_input_and_disabled_beta_do_not_authorize_access() {
    let temp = tempfile::tempdir().unwrap();
    let st = crate::memory::tests::state(temp.path());
    let origin = directory_for("ana", MEMBER);
    let project = "e".repeat(64);
    let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = count.clone();
    st.team_transport
        .mock(origin.clone(), move |destination, path, _| {
            assert_eq!(destination, AUTHORITY);
            assert_eq!(path, EXCHANGE);
            seen.fetch_add(1, Ordering::Relaxed);
            Box::pin(async { Ok(json!({"ok":true})) })
        });
    assert!(matches!(
        call(&st, &origin, AUTHORITY, &project, json!({})).await,
        Err(Error::UnknownProject)
    ));
    assert!(matches!(
        call(&st, &origin, AUTHORITY, &project, json!("a".repeat(LIMIT))).await,
        Err(Error::Invalid)
    ));
    settings::set(&st.hangar_dir, false).unwrap();
    assert!(matches!(
        call(&st, &origin, AUTHORITY, &project, json!({})).await,
        Err(Error::Disabled)
    ));
    assert_eq!(count.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn exchange_accepts_headers_after_both_directory_checks() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let client = build_http(hangar_core::net::http_client().no_proxy(), LIFETIME).unwrap();
    let url = format!("{address}{EXCHANGE}");
    let body = json!({});
    let exchange = hangar_peer_store::client::request(
        &client,
        &address,
        &url,
        None,
        reqwest::Method::POST,
        Some(&body),
    );
    let server = async {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n{}") {
            let mut part = [0u8; 1024];
            let count = socket.read(&mut part).await.unwrap();
            assert!(count > 0);
            request.extend_from_slice(&part[..count]);
        }
        let text = String::from_utf8(request).unwrap().to_ascii_lowercase();
        assert!(!text.contains("authorization:") && !text.contains("cookie:"));
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(12)).await;
        tokio::time::resume();
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").await.unwrap();
    };
    let (response, ()) = tokio::join!(exchange, server);
    assert_eq!(response.unwrap(), (200, Some(json!({}))));
    assert!(4 * DIRECTORY_WAIT + PROOF_WAIT < LIFETIME);
}
