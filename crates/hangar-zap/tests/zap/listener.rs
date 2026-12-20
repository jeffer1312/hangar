use std::sync::Arc;
use std::time::Duration;

use hangar_zap::{AgentRequest, Backoff, Endpoint, ListenerOptions, ZapClient, ZapEvent, ZapListener};
use serde_json::json;
use tokio::sync::mpsc;

use crate::fake::{CEILING, FakeZap, fixture, request_entry};

fn options() -> ListenerOptions {
    ListenerOptions {
        backoff: Backoff { initial: Duration::from_millis(10), max: Duration::from_millis(50) },
        ..ListenerOptions::default()
    }
}

fn listen(fake: &FakeZap) -> (ZapListener, mpsc::Receiver<AgentRequest>) {
    ZapListener::spawn(ZapClient::new(Endpoint::Unix(fake.socket.clone())), "gw-teste".to_owned(), options())
}

async fn next(requests: &mut mpsc::Receiver<AgentRequest>) -> AgentRequest {
    tokio::time::timeout(CEILING, requests.recv()).await.expect("pedido a tempo").expect("ouvinte vivo")
}

async fn stop(listener: ZapListener, mut requests: mpsc::Receiver<AgentRequest>) {
    listener.stop().await;
    let ended = tokio::time::timeout(CEILING, async {
        while requests.recv().await.is_some() {}
    });
    ended.await.expect("o ouvinte parou e soltou o canal");
}

fn message_event(seq: i64) -> String {
    let mut message = fixture("sse-mensagem.json");
    message["seq"] = json!(seq);
    format!("event: mensagem\ndata: {message}\n\n")
}

#[tokio::test]
async fn delivers_every_page_once_after_starting_the_gateway() {
    let fake = FakeZap::start().await;
    fake.set_pending((1..=150).map(request_entry).collect());

    let (listener, mut requests) = listen(&fake);
    let mut seqs = Vec::new();
    for _ in 0..150 {
        seqs.push(next(&mut requests).await.seq);
    }

    assert_eq!(seqs, (1..=150).collect::<Vec<_>>());
    assert_eq!(fake.calls_to("/agente/iniciar")[0].body["gateway"], "gw-teste");
    let pages: Vec<String> = fake.calls_to("/agente/pendentes").into_iter().map(|c| c.query).collect();
    assert_eq!(pages[..2], ["depois=0", "depois=100"]);
    let first_page = fake.calls().iter().position(|c| c.path == "/agente/pendentes").unwrap();
    let start = fake.calls().iter().position(|c| c.path == "/agente/iniciar").unwrap();
    assert!(start < first_page, "o gateway inicia antes de ler a fila");
    stop(listener, requests).await;
}

#[tokio::test]
async fn after_the_zap_restarts_nothing_repeats_and_nothing_is_lost() {
    let fake = FakeZap::start().await;
    fake.set_pending(vec![request_entry(18)]);
    let (listener, mut requests) = listen(&fake);
    assert_eq!(next(&mut requests).await.seq, 18);
    fake.wait_sse_connections(1).await;

    // O pedido 19 chega com o zap fora: nenhum evento o anuncia.
    fake.add_pending(request_entry(19));
    fake.close_sse();
    fake.wait_sse_connections(2).await;

    assert_eq!(next(&mut requests).await.seq, 19, "o 18 ainda pendente não volta");
    fake.wait_until("o gateway iniciado de novo", |calls| calls.iter().filter(|c| c.path == "/agente/iniciar").count() >= 2).await;
    stop(listener, requests).await;
}

#[tokio::test]
async fn an_event_rereads_from_zero_and_redeliver_brings_a_request_back() {
    let fake = FakeZap::start().await;
    fake.set_pending(vec![request_entry(25)]);
    let (listener, mut requests) = listen(&fake);
    assert_eq!(next(&mut requests).await.seq, 25);
    fake.wait_sse_connections(1).await;

    // Pedido de seq menor que voltou a valer (alguém autorizado de novo).
    fake.add_pending(request_entry(20));
    fake.push_sse(message_event(20));
    assert_eq!(next(&mut requests).await.seq, 20);

    listener.redeliver(25);
    assert_eq!(next(&mut requests).await.seq, 25);
    stop(listener, requests).await;
}

#[tokio::test]
async fn sse_frame_split_in_two_writes_arrives_as_one_event() {
    let fake = FakeZap::start().await;
    let (listener, requests) = listen(&fake);
    let mut events = listener.subscribe();
    fake.wait_sse_connections(1).await;

    let frame = message_event(41);
    let (head, tail) = frame.split_at(frame.len() / 2);
    fake.push_sse(head.to_owned());
    fake.push_sse(tail.to_owned());

    let event = tokio::time::timeout(CEILING, events.recv()).await.expect("evento a tempo").expect("evento");
    let ZapEvent::Message(message) = event else { panic!("{event:?}") };
    assert_eq!((message.seq, message.text.as_str()), (41, "Tudo certo, levo o bolo."));
    stop(listener, requests).await;
}

#[tokio::test]
async fn reconnect_waits_double_up_to_the_cap() {
    let dir = tempfile::tempdir().unwrap();
    let (waits, mut waited) = mpsc::channel::<Duration>(1);
    let pause: hangar_zap::Pause = Arc::new(move |duration| {
        let waits = waits.clone();
        Box::pin(async move {
            let _ = waits.send(duration).await;
        })
    });
    let options = ListenerOptions {
        backoff: Backoff { initial: Duration::from_millis(100), max: Duration::from_millis(400) },
        pause,
        ..ListenerOptions::default()
    };
    let client = ZapClient::new(Endpoint::Unix(dir.path().join("zap.sock")));
    let (listener, requests) = ZapListener::spawn(client, "gw-teste".to_owned(), options);

    let mut seen = Vec::new();
    for _ in 0..5 {
        seen.push(tokio::time::timeout(CEILING, waited.recv()).await.expect("espera a tempo").expect("ouvinte vivo"));
    }

    let ms = Duration::from_millis;
    assert_eq!(seen, [ms(100), ms(200), ms(400), ms(400), ms(400)]);
    stop(listener, requests).await;
}
