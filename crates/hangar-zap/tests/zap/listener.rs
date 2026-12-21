use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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
async fn each_start_of_the_gateway_is_signalled_after_the_zap_accepts_it() {
    let fake = FakeZap::start().await;
    let (listener, requests) = listen(&fake);
    let mut starts = listener.starts();

    for n in 1..=2 {
        tokio::time::timeout(CEILING, starts.changed()).await.expect("sinal a tempo").expect("ouvinte vivo");
        assert_eq!(*starts.borrow_and_update(), n);
        assert_eq!(fake.calls_to("/agente/iniciar").len(), usize::try_from(n).unwrap(), "o sinal vem depois do iniciar");
        // O zap que reinicia pede outro iniciar.
        fake.close_sse();
    }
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
async fn a_reused_seq_with_another_message_is_a_new_request() {
    let fake = FakeZap::start().await;
    fake.set_pending(vec![request_entry(30)]);
    let (listener, mut requests) = listen(&fake);
    let first = next(&mut requests).await;
    assert_eq!((first.seq, first.id.as_str()), (30, "H1"));
    fake.wait_sse_connections(1).await;

    // A conversa apagada leva o pedido 30, e a mensagem seguinte herda o seq.
    let mut reused = request_entry(30);
    reused["id"] = json!("H9");
    fake.set_pending(vec![reused]);
    fake.push_sse(message_event(30));

    let second = next(&mut requests).await;
    assert_eq!((second.seq, second.id.as_str()), (30, "H9"));
    stop(listener, requests).await;
}

#[tokio::test]
async fn while_the_queue_fails_only_a_reconnection_cuts_the_retry_wait() {
    let fake = FakeZap::start().await;
    fake.set_agent_account(false);
    // A primeira espera (a do leitor, depois da leitura que falhou) não acaba; as outras voltam já.
    let (waits, mut waited) = mpsc::unbounded_channel::<Duration>();
    let held = Arc::new(AtomicBool::new(false));
    let pause: hangar_zap::Pause = Arc::new(move |duration| {
        let _ = waits.send(duration);
        let first = !held.swap(true, Ordering::SeqCst);
        Box::pin(async move {
            if first {
                std::future::pending::<()>().await;
            }
        })
    });
    let client = ZapClient::new(Endpoint::Unix(fake.socket.clone()));
    let (listener, mut requests) = ZapListener::spawn(client, "gw-teste".to_owned(), ListenerOptions { pause, ..options() });
    let mut events = listener.subscribe();
    let first_wait = tokio::time::timeout(CEILING, waited.recv()).await.expect("espera a tempo").expect("ouvinte vivo");
    assert_eq!(first_wait, Duration::from_millis(10));
    let error = listener.queue_error().expect("o erro da fila fica à vista");
    assert!(error.contains("404"), "{error}");
    assert_eq!(*listener.starts().borrow(), 0, "o iniciar recusado não conta");

    for frame in [
        "event: presenca\ndata: {\"jid\":\"5511999990011@s.whatsapp.net\",\"estado\":\"digitando\"}\n\n".to_owned(),
        "event: recibo\ndata: {\"conversa\":\"5511999990011@s.whatsapp.net\",\"ids\":[\"A2\"],\"estado\":\"lida\"}\n\n".to_owned(),
        message_event(7),
    ] {
        fake.push_sse(frame);
    }
    for _ in 0..3 {
        tokio::time::timeout(CEILING, events.recv()).await.expect("evento a tempo").expect("evento");
    }

    // A conta volta a ser de agente e o zap reinicia: a reconexão relê sem esperar.
    fake.set_agent_account(true);
    fake.set_pending(vec![request_entry(7)]);
    fake.close_sse();
    assert_eq!(next(&mut requests).await.seq, 7);
    // A reentrega pede uma leitura depois da da reconexão: quando o 7 volta, nenhuma outra está no meio.
    listener.redeliver(7);
    assert_eq!(next(&mut requests).await.seq, 7);

    assert_eq!(fake.calls_to("/agente/iniciar").len(), 2, "os eventos na espera de erro não releram a fila");
    assert_eq!(listener.queue_error(), None);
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

/// O zap quieto manda só o `: ping`, um comentário SSE que não vira evento: por mais que o limite de silêncio (90 s), ele
/// mantém a conexão, sem reconectar. No relógio parado do tokio, os 25 s entre pings andam sozinhos.
#[tokio::test(start_paused = true)]
async fn pings_alone_keep_the_events_open_past_the_idle_limit() {
    let fake = FakeZap::start().await;
    fake.ping_every(Duration::from_secs(25));
    let (listener, requests) = listen(&fake);
    fake.wait_sse_connections(1).await;

    // Doze pings são 300 s, mais de três vezes o limite; o teto só estoura se o relógio parar de andar.
    fake.wait_pings(12, Duration::from_secs(3600)).await;
    assert_eq!(fake.calls_to("/eventos").len(), 1, "o ping conta como sinal de vida");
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
