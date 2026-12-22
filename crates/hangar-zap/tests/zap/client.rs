use std::path::Path;

use hangar_zap::{AgentAccount, AgentRequest, Endpoint, Outcome, ZapClient, ZapError};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};

use crate::fake::{FakeZap, fixture, restart_uncertain};

fn client(fake: &FakeZap) -> ZapClient {
    ZapClient::new(Endpoint::Unix(fake.socket.clone()))
}

fn group_request() -> AgentRequest {
    let entries: Vec<AgentRequest> = serde_json::from_value(fixture("agente-pendentes-grupo.json")).expect("pedidos");
    entries.into_iter().find(AgentRequest::is_group).expect("pedido de grupo")
}

#[tokio::test]
async fn client_reads_status_profile_connection_and_account() {
    let fake = FakeZap::start().await;
    let zap = client(&fake);

    let status = zap.status().await.expect("status");
    assert!(status.connected && status.synced);
    assert_eq!(status.jid, "5511999990001@s.whatsapp.net");

    let profile = zap.profile().await.expect("perfil");
    assert_eq!((profile.jid.as_str(), profile.name.as_str()), ("5511999990001@s.whatsapp.net", "Conta Fictícia"));

    let connection = zap.connection().await.expect("estado");
    assert!(connection.connected);
    assert_eq!(connection.jid, "5511999990001@s.whatsapp.net");
    assert_eq!(connection.pairing, None);

    let account = zap.account().await.expect("conta");
    assert_eq!(account.owner, "5511999990002@s.whatsapp.net");
    assert_eq!(account.allowed, ["5511999990002@s.whatsapp.net", "5511999990012@s.whatsapp.net"]);
    assert_eq!(account.groups, ["120363000000000077@g.us"]);
}

/// O dono se reconhece pelo número: o JID com o aparelho e o número sem o sufixo são o mesmo; outro número, grupo e
/// `@lid` não.
#[test]
fn account_owner_is_matched_by_the_number_without_device_or_suffix() {
    let account = AgentAccount { owner: "5521999990011".to_owned(), ..AgentAccount::default() };
    assert!(account.is_owner("5521999990011:7@s.whatsapp.net"));
    assert!(account.is_owner("5521999990011@s.whatsapp.net"));
    for other in ["5521999990012@s.whatsapp.net", "120363000000000077@g.us", "5521999990011@lid", ""] {
        assert!(!account.is_owner(other), "{other}");
    }
    assert!(!AgentAccount::default().is_owner(""), "sem dono ninguém é o dono");
}

/// O dono digitado com o nono dígito é o mesmo que o WhatsApp registra sem ele, e o contrário. O número fixo e o de outro
/// país não perdem algarismo.
#[test]
fn account_owner_is_the_same_with_and_without_the_ninth_digit() {
    let owned = |owner: &str| AgentAccount { owner: owner.to_owned(), ..AgentAccount::default() };
    assert!(owned("5521999990011").is_owner("552199990011@s.whatsapp.net"));
    assert!(owned("552199990011@s.whatsapp.net").is_owner("5521999990011@s.whatsapp.net"));
    assert!(!owned("5521933330011").is_owner("552133330011@s.whatsapp.net"), "o fixo não é o celular");
    assert!(!owned("4421999990011").is_owner("442199990011@s.whatsapp.net"), "a regra é só do Brasil");
}

#[tokio::test]
async fn saving_the_account_sends_only_owner_allowed_and_groups() {
    let fake = FakeZap::start().await;
    let account = AgentAccount {
        owner: "5511999990002@s.whatsapp.net".to_owned(),
        allowed: vec!["5511999990012@s.whatsapp.net".to_owned()],
        groups: vec![],
    };

    let saved = client(&fake).save_account(&account).await.expect("conta gravada");

    assert_eq!(saved, account);
    let posted = &fake.calls_to("/conta")[0];
    assert_eq!(posted.method, "POST");
    assert_eq!(
        posted.body,
        json!({"dono": "5511999990002@s.whatsapp.net", "autorizados": ["5511999990012@s.whatsapp.net"], "grupos": []})
    );
}

/// A busca vai codificada na query, e as chaves do zap (`JID`, `Nome`, `Numero` e `participantes` da fixture do socket)
/// chegam lidas; o grupo sem `participantes` fica com 0, o tamanho desconhecido.
#[tokio::test]
async fn contacts_search_goes_encoded_and_reads_the_zap_keys() {
    let fake = FakeZap::start().await;

    let contacts = client(&fake).contacts(" João & Ana ").await.expect("contatos");

    assert_eq!(fake.calls_to("/contatos")[0].query, "q=Jo%C3%A3o%20%26%20Ana");
    let ana = contacts.iter().find(|c| c.jid == "5511999990011@s.whatsapp.net").expect("contato de telefone");
    assert_eq!((ana.name.as_str(), ana.number.as_str()), ("Ana Fictícia", "5511999990011"));
    let groups: Vec<_> = contacts.iter().filter_map(|c| c.chat()).filter(|(_, group)| *group).map(|(jid, _)| jid).collect();
    assert!(groups.contains(&"120363000000000012@g.us".to_owned()), "{groups:?}");
    let size = |jid: &str| contacts.iter().find(|c| c.jid == jid).map(|c| c.participants);
    assert_eq!((size("120363000000000012@g.us"), size("120363000000000011@g.us")), (Some(12), Some(0)));
    assert!(contacts.iter().any(|c| c.jid.ends_with("@newsletter") && c.chat().is_none()), "canal não entra na lista");
}

#[tokio::test]
async fn pairing_asks_for_qr_and_for_a_code_by_phone() {
    let fake = FakeZap::start().await;
    let zap = client(&fake);

    zap.request_pairing_qr().await.expect("QR pedido");
    let code = zap.request_pairing_code("5511999990002").await.expect("código");

    assert_eq!(fake.calls_to("/api/pareamento/qr")[0].method, "POST");
    assert_eq!(fake.calls_to("/api/pareamento/codigo")[0].body, json!({"telefone": "5511999990002"}));
    assert_eq!((code.code.as_str(), code.phone.as_str(), code.valid_until), ("ABCD-EFGH", "5511999990002", 1796656900));
}

/// O logout confirmado não traz aviso; o não confirmado (502) é sucesso com o aviso, porque a sessão daqui saiu; a
/// recusa (409) volta como erro com a frase do zap, sem nada ter mudado.
#[tokio::test]
async fn disconnect_tells_a_confirmed_logout_an_unconfirmed_one_and_a_refusal_apart() {
    let fake = FakeZap::start().await;
    let zap = client(&fake);

    assert_eq!(zap.disconnect().await.expect("logout confirmado"), None);
    assert_eq!(fake.calls_to("/api/desconectar")[0].method, "POST");

    let unconfirmed = "o WhatsApp não confirmou o logout (prazo); a sessão daqui saiu, confira os aparelhos conectados no celular";
    fake.set_logout(502, json!({"erro": unconfirmed}));
    assert_eq!(zap.disconnect().await.expect("a sessão daqui saiu").as_deref(), Some(unconfirmed));

    fake.set_logout(409, json!({"erro": "a conta não tem sessão para desconectar"}));
    let error = zap.disconnect().await.expect_err("sem sessão, nada a desconectar");
    let ZapError::Status { status, message } = &error else { panic!("{error:?}") };
    assert_eq!((*status, message.as_str()), (409, "a conta não tem sessão para desconectar"));
    assert_eq!(fake.calls_to("/api/desconectar").len(), 3);
}

#[tokio::test]
async fn agent_queue_starts_lists_claims_and_finishes() {
    let fake = FakeZap::start().await;
    fake.set_pending(fixture("agente-pendentes-grupo.json").as_array().unwrap().clone());
    let zap = client(&fake);

    zap.start_agent("gw-1", "Hangar").await.expect("iniciar");
    let pending = zap.pending(0).await.expect("pendentes");
    zap.claim("gw-1", 21).await.expect("assumir");
    zap.finish("gw-1", 21, Outcome::Uncertain, "caiu no meio").await.expect("concluir");

    assert_eq!(fake.calls_to("/agente/iniciar")[0].body, json!({"gateway": "gw-1", "nome": "Hangar"}));
    assert_eq!(fake.calls_to("/agente/pendentes")[0].query, "depois=0");
    assert_eq!(fake.calls_to("/agente/assumir")[0].body, json!({"seq": 21, "gateway": "gw-1"}));
    assert_eq!(
        fake.calls_to("/agente/concluir")[0].body,
        json!({"seq": 21, "gateway": "gw-1", "estado": "incerto", "erro": "caiu no meio"})
    );
    let group = &pending[0];
    assert_eq!(group.seq, 21);
    assert_eq!(group.chat, "120363000000000077@g.us");
    assert_eq!(group.requester, "5511999990002@s.whatsapp.net");
    assert_eq!(group.text, "@Hermes resuma a mesa fictícia.");
    assert!(group.is_group() && group.direct_mention);
    let direct = &pending[1];
    assert_eq!((direct.seq, direct.chat.as_str()), (22, "5511999990002@s.whatsapp.net"));
    assert!(!direct.is_group() && !direct.direct_mention);
}

#[tokio::test]
async fn agent_state_reads_the_occurrences_and_spots_the_requests_a_restart_left_uncertain() {
    let fake = FakeZap::start().await;
    let mut body = fixture("sock-automacao.json");
    body["estado"]["ocorrencias"].as_array_mut().unwrap().push(restart_uncertain(23));
    fake.set_automation(body);
    let zap = client(&fake);

    let occurrences = zap.agent_state().await.expect("estado da fila").occurrences;

    let read: Vec<(&str, &str, bool)> = occurrences.iter().map(|o| (o.origin.as_str(), o.identity.as_str(), o.left_by_restart())).collect();
    assert_eq!(read, [("Resposta", "resposta-ficticia-2", false), ("Pedido", "20", false), ("Pedido", "23", true)]);
    let uncertain = &occurrences[2];
    assert_eq!(
        (uncertain.chat.as_str(), uncertain.text.as_str(), uncertain.at),
        ("5511999990012@s.whatsapp.net", "Hermes, confira a agenda fictícia.", 1796656700)
    );
    assert_eq!(fake.calls_to("/automacao")[0].method, "GET");

    fake.set_agent_account(false);
    assert!(zap.agent_state().await.expect("conta que não é de agente").occurrences.is_empty());
}

#[tokio::test]
async fn group_reply_proves_the_claim_with_seq_and_gateway_headers() {
    let fake = FakeZap::start().await;
    let request = group_request();

    let sent = client(&fake).reply("gw-1", &request, "hangar-r1-21", "Resumo pronto.").await.expect("resposta no grupo");

    assert_eq!(sent.id, "3EB0HERMES01");
    let call = &fake.calls_to("/agente/enviar")[0];
    assert_eq!(call.body, json!({"chave": "hangar-r1-21", "para": "120363000000000077@g.us", "texto": "Resumo pronto."}));
    assert_eq!(call.headers.get("x-zap-seq").map(|v| v.to_str().unwrap()), Some("21"));
    assert_eq!(call.headers.get("x-zap-gateway").map(|v| v.to_str().unwrap()), Some("gw-1"));
}

#[tokio::test]
async fn notice_to_the_owner_goes_without_a_claim() {
    let fake = FakeZap::start().await;

    let sent = client(&fake).send("hangar-aviso-1", "5511999990002@s.whatsapp.net", "Chegou um e-mail.").await.expect("aviso");

    assert_eq!(sent.at, "2026-12-07T12:33:21-03:00");
    let call = &fake.calls_to("/agente/enviar")[0];
    assert_eq!(call.body["para"], "5511999990002@s.whatsapp.net");
    assert!(call.headers.get("x-zap-seq").is_none());
}

#[tokio::test]
async fn refusal_comes_back_with_status_and_the_zap_message() {
    let fake = FakeZap::start().await;

    let error = client(&fake).claim("gw-1", 99).await.expect_err("pedido já assumido");

    assert_eq!(error.status(), Some(409));
    let ZapError::Status { message, .. } = &error else { panic!("{error:?}") };
    assert_eq!(message, "pedido indisponível, não autorizado ou já assumido");
}

#[tokio::test]
async fn missing_socket_is_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let zap = ZapClient::new(Endpoint::Unix(dir.path().join("zap.sock")));

    let error = zap.status().await.expect_err("sem zap");

    assert!(matches!(error, ZapError::Unavailable { .. }), "{error:?}");
}

/// Atende uma conexão pela porta: devolve a primeira linha e responde o `/status` da fixture.
async fn keyed_port_once(listener: tokio::net::TcpListener) -> String {
    let (stream, _) = listener.accept().await.expect("conexão");
    let mut reader = BufReader::new(stream);
    let mut preamble = String::new();
    reader.read_line(&mut preamble).await.expect("primeira linha");
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        request.push(reader.read_u8().await.expect("pedido HTTP"));
    }
    assert!(request.starts_with(b"GET /status HTTP/1.1\r\n"), "{}", String::from_utf8_lossy(&request));
    let body = serde_json::to_vec(&fixture("sock-status.json")).unwrap();
    let head = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
    let stream = reader.get_mut();
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(&body).await.unwrap();
    stream.shutdown().await.unwrap();
    preamble
}

fn write_address(path: &Path, port: u16, key: &str) {
    std::fs::write(path, format!("{port}\r\n{key}\r\n")).unwrap();
}

#[tokio::test]
async fn keyed_port_opens_with_the_key_line_before_http() {
    let dir = tempfile::tempdir().unwrap();
    let address = dir.path().join("zap.sock");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    write_address(&address, listener.local_addr().unwrap().port(), "ab01ff");
    let server = tokio::spawn(keyed_port_once(listener));

    let status = ZapClient::new(Endpoint::KeyedPort(address)).status().await.expect("status pela porta");

    assert_eq!(server.await.unwrap(), "ZAP ab01ff\n");
    assert_eq!(status.jid, "5511999990001@s.whatsapp.net");
}

#[tokio::test]
async fn keyed_port_with_broken_address_file_is_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let address = dir.path().join("zap.sock");
    std::fs::write(&address, "porta\nchave").unwrap();

    let error = ZapClient::new(Endpoint::KeyedPort(address)).status().await.expect_err("arquivo inválido");

    assert!(matches!(error, ZapError::Unavailable { .. }), "{error:?}");
}

#[tokio::test]
async fn event_stream_types_messages_and_pairing_and_names_the_rest() {
    use futures_util::StreamExt as _;
    use hangar_zap::ZapEvent;

    let fake = FakeZap::start().await;
    let mut events = client(&fake).events().await.expect("eventos");
    fake.wait_sse_connections(1).await;
    fake.push_sse(crate::fake::sse_flow());
    let pairing = json!({"qr": "2@abc", "qrVencido": false, "codigo": null, "confirmado": false, "desconectada": false, "erro": ""});
    fake.push_sse(format!("event: pareamento\ndata: {pairing}\n\n"));

    let mut names = Vec::new();
    let mut first = None;
    let mut qr = None;
    while qr.is_none() {
        let event = tokio::time::timeout(crate::fake::CEILING, events.next()).await.expect("evento a tempo").expect("fluxo aberto").expect("evento");
        match event {
            ZapEvent::Message(m) => first = Some(m),
            ZapEvent::Pairing(p) => qr = Some(p.qr),
            ZapEvent::Other(name) => names.push(name),
        }
    }

    let first = first.expect("mensagem do fluxo");
    assert_eq!((first.seq, first.chat.as_str(), first.text.as_str()), (2, "5511999990011@s.whatsapp.net", "Tudo certo, levo o bolo."));
    assert!(first.from_me);
    assert_eq!(first.reactions[0].emoji, "👍");
    assert_eq!(qr.as_deref(), Some("2@abc"));
    let expected: Vec<Value> = ["conversa", "conversa", "recibo", "presenca", "presenca", "recarregar", "antigas", "automacao", "politica", "anonimo", "abrir", "foco"]
        .into_iter()
        .map(Value::from)
        .collect();
    assert_eq!(names.into_iter().map(Value::from).collect::<Vec<_>>(), expected);
}
