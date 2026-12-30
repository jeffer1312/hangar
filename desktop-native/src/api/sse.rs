use std::time::Duration;
use async_channel::Sender;
use eventsource_stream::Eventsource;
use futures::{FutureExt, StreamExt};
use serde_json::Value;
use tokio::sync::oneshot;
use super::{Api, Failure, diary, dto::{ChatEvent, ChatEventExt, unreadable_event}};

pub struct Frame {
    pub event: String,
    pub data: Value,
    /// O `id:` do quadro (`<stem>:<offset>` no transcript; herdado nos quadros sem o seu).
    pub id: String,
    pub applied: oneshot::Sender<bool>,
}

/// Um quadro do lote: tipo, dados e o `id:` (`<stem>:<offset>` no transcript; herdado nos quadros sem o seu).
pub struct Wire { pub event: String, pub data: Value, pub id: String }

pub struct FrameBatch {
    pub frames: Vec<Wire>,
    pub applied: oneshot::Sender<bool>,
}

pub enum Update {
    Online,
    Frame(Frame),
    /// Rajada de eventos da conversa entregues juntos num único ciclo da interface.
    Frames(FrameBatch),
    /// Entrega inicial concluída: o que o servidor guardou já chegou.
    CaughtUp,
    Offline(Failure),
}

/// O servidor escreve o que guardou de uma vez; o silêncio depois disso marca o fim da entrega inicial
/// quando o servidor ainda não envia `caught_up`.
const QUIET: Duration = Duration::from_millis(30);
/// Teto de eventos agrupados num único ciclo da UI durante rajadas ao vivo.
const BATCH_MAX: usize = 64;
/// Na carga inicial (`!caught_up`), agrupa o lote inteiro num único roundtrip GPUI.
const BATCH_MAX_INITIAL: usize = 256;
/// Micro-janela só durante a carga inicial (`!caught_up`) quando o buffer imediato esvazia.
const BATCH_COALESCE: Duration = Duration::from_millis(2);

fn parse_item(
    api: &Api,
    name: Option<&str>,
    item: &eventsource_stream::Event,
    wire_id: &mut String,
    pinged: &mut bool,
    started: &mut bool,
) -> Result<(Value, Option<String>), Failure> {
    let is_message = item.event == "message" || item.event == "queue_confirmed";
    let mut data = match serde_json::from_str::<Value>(&item.data) {
        Ok(data) => data,
        Err(_) if is_message => Value::Null,
        Err(_) => {
            if name.is_none() && item.event == "sessions" { diary::list_failed(api, diary::LIST_EVENTS, "json_invalido"); }
            return Err(Failure::local("invalid_response"));
        }
    };
    // Recusar a mensagem derrubaria o fluxo, e a reabertura pelo mesmo cursor a traria de novo, para sempre.
    let chat_event = is_message.then(|| <ChatEvent as serde::Deserialize>::deserialize(&data).unwrap_or_else(|_| {
        diary::screen_line(api, serde_json::json!({"evento": "sse.quadro_falhou", "nivel": "aviso", "tela": "chat"}));
        let shown = unreadable_event(&data, &item.id);
        data = serde_json::to_value(&shown).unwrap_or_default();
        shown
    }));
    let candidate = if name.is_some() && item.event == "message" && item.id != *wire_id
        && valid_cursor(&item.id) && chat_event.as_ref().is_some_and(|event| !event.queued()) {
        Some(item.id.clone())
    } else { None };
    *wire_id = item.id.clone();
    *started |= *pinged && item.event != "ping";
    *pinged |= item.event == "ping";
    // Rodada da lista que o servidor não montou: o app mantém a anterior, e o diário fica sabendo.
    if name.is_none() && item.event == "list_error" { diary::list_failed(api, diary::LIST_EVENTS, "produtor_falhou"); }
    Ok((data, candidate))
}

pub async fn run(api: Api, name: Option<String>, tx: Sender<Update>) {
    run_from(api, name, None, tx).await;
}

pub async fn run_from(api: Api, name: Option<String>, initial_cursor: Option<String>, tx: Sender<Update>) {
    let mut cursor = initial_cursor.unwrap_or_default();
    let mut attempt = 0u32;
    loop {
        // Assinado antes da decisão: a credencial que chegar durante ela também reconecta.
        let mut rerouted = super::route::rerouted(&api);
        let mut music = super::music::wanted();
        super::route::ensure(&api).await;
        let connected_at = tokio::time::Instant::now();
        // Por que o fluxo já aberto caiu, para o `sse.caiu`; a abertura que falha `Api::stream` já levou.
        let mut dropped: Option<&'static str> = None;
        // Quadro já com a interface e ainda sem a resposta dela: a troca de rota não perde o avanço do cursor.
        let mut unconfirmed: Option<(oneshot::Receiver<bool>, bool, Option<String>)> = None;
        let session = async {
            let response = api.stream(name.as_deref(), &cursor).await?;
            if tx.send(Update::Online).await.is_err() { return Ok(()); }
            let mut events = response.bytes_stream().eventsource();
            let mut wire_id = cursor.clone();
            // Só o que vem depois do primeiro ping é a conversa: o ping sai antes de o servidor lê-la, e o `nav` antes do ping.
            let (mut pinged, mut started, mut caught_up) = (false, false, name.is_none());
            let mut pending_next = None;
            loop {
                let next = match pending_next.take() {
                    Some(next) => next,
                    None => {
                        let waited = if started && !caught_up {
                            match tokio::time::timeout(QUIET, events.next()).await {
                                Ok(next) => Ok(next),
                                Err(_) => {
                                    caught_up = true;
                                    if tx.send(Update::CaughtUp).await.is_err() { return Ok(()); }
                                    tokio::time::timeout(Duration::from_secs(25), events.next()).await
                                }
                            }
                        } else {
                            tokio::time::timeout(Duration::from_secs(25), events.next()).await
                        };
                        let Ok(next) = waited else {
                            dropped = Some("silencio");
                            return Err(Failure::local("network_error"));
                        };
                        next
                    }
                };
                let item = match next {
                    Some(Ok(item)) => item,
                    Some(Err(error)) => {
                        if let eventsource_stream::EventStreamError::Transport(error) = &error {
                            dropped = Some(if error.is_timeout() { "timeout" } else { "rede" });
                        }
                        return Err(Failure::local("invalid_response"));
                    }
                    None => {
                        dropped = Some("servidor_fechou");
                        return Err(Failure::local("network_error"));
                    }
                };
                // Host do Connect conferido de fora: pode virar a rota sem reiniciar o app.
                if name.is_none() && item.event == "connect" {
                    let host = serde_json::from_str::<Value>(&item.data).ok().and_then(|data| data.get("host")?.as_str().map(str::to_owned));
                    tokio::spawn(super::route::connect_event(api.clone(), host));
                    continue;
                }
                if name.is_some() && item.event == "caught_up" {
                    if !caught_up {
                        caught_up = true;
                        if tx.send(Update::CaughtUp).await.is_err() { return Ok(()); }
                    }
                    continue;
                }
                let first_event = item.event.clone();
                let (data, mut batch_cursor) = parse_item(&api, name.as_deref(), &item, &mut wire_id, &mut pinged, &mut started)?;
                let mut frames = vec![Wire { event: first_event.clone(), data, id: item.id.clone() }];
                let mut saw_caught_up = false;
                // Na conversa, agrupa eventos já prontos no stream num único roundtrip GPUI; `reset` sempre vai só.
                if name.is_some() && first_event != "reset" {
                    let cap = if !caught_up { BATCH_MAX_INITIAL } else { BATCH_MAX };
                    while frames.len() < cap {
                        let polled = match events.next().now_or_never() {
                            Some(ready) => Some(ready),
                            None if !caught_up => tokio::time::timeout(BATCH_COALESCE, events.next()).await.ok(),
                            None => None,
                        };
                        let Some(next_res) = polled else { break };
                        match next_res {
                            Some(Ok(next_item)) if next_item.event == "caught_up" => {
                                saw_caught_up = true;
                                break;
                            }
                            Some(Ok(next_item)) if next_item.event != "reset" => {
                                let (next_data, next_cursor) = parse_item(&api, name.as_deref(), &next_item, &mut wire_id, &mut pinged, &mut started)?;
                                if next_cursor.is_some() { batch_cursor = next_cursor; }
                                frames.push(Wire { event: next_item.event, data: next_data, id: next_item.id });
                            }
                            other => {
                                pending_next = Some(other);
                                break;
                            }
                        }
                    }
                }
                let (applied, received) = oneshot::channel();
                let update = if frames.len() == 1 {
                    let Wire { event, data, id } = frames.pop().unwrap();
                    Update::Frame(Frame { event, data, id, applied })
                } else {
                    Update::Frames(FrameBatch { frames, applied })
                };
                if tx.send(update).await.is_err() { return Ok(()); }
                let (applied, ..) = unconfirmed.insert((received, first_event == "reset", batch_cursor));
                let applied = applied.await.unwrap_or(false);
                let (_, reset, next) = unconfirmed.take().expect("quadro à espera da interface");
                if !applied {
                    if name.is_none() && first_event == "sessions" && !tx.is_closed() { diary::list_failed(&api, diary::LIST_EVENTS, "json_invalido"); }
                    return Err(Failure::local("invalid_response"));
                }
                advance(&mut cursor, reset, next);
                if saw_caught_up && !caught_up {
                    caught_up = true;
                    if tx.send(Update::CaughtUp).await.is_err() { return Ok(()); }
                }
            }
        };
        let outcome = tokio::select! {
            outcome = session => outcome,
            // Rota decidida de novo (credencial do Connect nova): reconecta já, sem passar por fora do ar.
            Ok(()) = rerouted.changed() => {
                if let Some((applied, reset, next)) = unconfirmed.take() && applied.await.unwrap_or(false) { advance(&mut cursor, reset, next); }
                attempt = 0;
                continue;
            }
            // Player do PC ligado ou desligado: a mesma reconexão, com ou sem o pedido da música.
            Ok(()) = music.changed(), if name.is_none() && api.is_loopback() => {
                if let Some((applied, reset, next)) = unconfirmed.take() && applied.await.unwrap_or(false) { advance(&mut cursor, reset, next); }
                attempt = 0;
                continue;
            }
        };
        if tx.is_closed() { return; }
        let failure = match outcome { Ok(()) => return, Err(e) => e };
        if let Some(code) = dropped { diary::stream_dropped(&api, &api.endpoint(name.as_deref(), Some("events")), code); }
        super::route::forget(&api);
        // 410 é convite encerrado: tentar de novo não o traz de volta.
        let stop = matches!(failure.status, Some(401 | 403 | 410));
        if connected_at.elapsed() >= Duration::from_secs(10) { attempt = 0; }
        let delay = failure.retry_after.map(|seconds| seconds.max(1))
            .unwrap_or_else(|| (1u64 << attempt.min(5)).min(30));
        if tx.send(Update::Offline(failure)).await.is_err() || stop { return; }
        attempt = attempt.saturating_add(1);
        tokio::time::sleep(Duration::from_secs(delay)).await;
    }
}

/// O cursor depois do quadro que a interface aplicou: `reset` recomeça, e quadro antigo não o faz recuar.
fn advance(cursor: &mut String, reset: bool, next: Option<String>) {
    if reset { cursor.clear(); } else if let Some(next) = next.filter(|next| advances(cursor, next)) { *cursor = next; }
}

fn valid_cursor(id: &str) -> bool {
    cursor_position(id).is_some()
}

/// O cursor não recua: quadro de posição menor no mesmo transcript é reenvio, e voltar a ele repetiria o reenvio.
pub fn advances(current: &str, next: &str) -> bool {
    match (cursor_position(current), cursor_position(next)) {
        (Some((stem, at)), Some((next_stem, next_at))) => stem != next_stem || next_at >= at,
        _ => true,
    }
}

/// `<stem>:<offset>` do transcript: stem não vazio e posição decimal.
pub fn cursor_position(id: &str) -> Option<(&str, u64)> {
    let (stem, offset) = id.rsplit_once(':')?;
    if stem.is_empty() || offset.is_empty() || !offset.bytes().all(|byte| byte.is_ascii_digit()) { return None; }
    Some((stem, offset.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn cursor_never_moves_back_inside_the_same_transcript() {
        assert!(advances("", "s:10") && advances("s:10", "s:20") && advances("s:10", "outro:1"));
        assert!(!advances("s:900", "s:20"));
    }

    #[test]
    fn cursor_requires_stem_and_decimal_offset() {
        assert!(valid_cursor("abc:40"));
        for value in ["", "abc:", ":40", "abc:4x"] {
            assert!(!valid_cursor(value), "accepted {value:?}");
        }
    }

    #[tokio::test]
    async fn parser_keeps_split_utf8_crlf_multiline_data_and_inherited_id() {
        let source = ": comment\r\nevent: message\r\ndata: {\"text\":\"a ☃\",\r\ndata: \"id\":1}\r\nid: abc:40\r\n\r\nevent: ping\r\ndata: {}\r\n\r\n";
        let bytes = source.as_bytes();
        let snowman = bytes.windows(3).position(|window| window == "☃".as_bytes()).unwrap();
        let chunks: Vec<Result<Vec<u8>, std::io::Error>> = vec![
            Ok(bytes[..snowman + 1].to_vec()),
            Ok(bytes[snowman + 1..snowman + 2].to_vec()),
            Ok(bytes[snowman + 2..].to_vec()),
        ];
        let mut events = futures::stream::iter(chunks).eventsource();
        let first = events.next().await.unwrap().unwrap();
        assert_eq!(first.event, "message");
        assert_eq!(first.id, "abc:40");
        assert_eq!(first.data, "{\"text\":\"a ☃\",\n\"id\":1}");
        let second = events.next().await.unwrap().unwrap();
        assert_eq!(second.event, "ping");
        assert_eq!(second.id, "abc:40");
        assert_eq!(second.data, "{}");
        assert!(events.next().await.is_none());
    }

    #[tokio::test]
    async fn list_keeps_the_connect_event_and_reconnects_when_rerouted_without_going_offline() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        // Cada abertura recebe o `connect` e a lista e fica aberta até o fim do teste.
        let server = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((mut stream, _)) = listener.accept().await {
                let (mut request, mut byte) = (Vec::new(), [0u8; 1]);
                while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte).await.unwrap_or(0) == 1 { request.push(byte[0]); }
                let body = "event: connect\ndata: {\"host\":null}\n\nevent: sessions\ndata: []\n\n";
                let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n{body}").as_bytes()).await;
                held.push(stream);
            }
        });
        let api = Api::new(&address, "owner").unwrap();
        let (tx, rx) = async_channel::bounded(16);
        let stream = tokio::spawn(run(api.clone(), None, tx));
        let next = async || tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.expect("o stream travou").expect("o stream acabou");
        let mut events = Vec::new();
        for _ in 0..2 {
            match next().await {
                Update::Online => events.push("online".to_owned()),
                Update::Frame(frame) => { events.push(frame.event); let _ = frame.applied.send(true); }
                _ => events.push("outro".to_owned()),
            }
        }
        assert_eq!(events, ["online", "sessions"], "o `connect` fica com a rota, fora da lista");
        super::super::route::reroute(&api.identity());
        let again = next().await;
        stream.abort();
        server.abort();
        assert!(matches!(again, Update::Online), "reconecta sem passar por fora do ar");
    }

    #[tokio::test]
    async fn a_frame_applied_after_the_reroute_still_moves_the_cursor_of_the_new_stream() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        // Cada abertura conta o `Last-Event-ID` com que chegou e recebe um quadro da conversa.
        let (opened_tx, opened) = async_channel::unbounded::<Option<String>>();
        let server = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((mut stream, _)) = listener.accept().await {
                let (mut request, mut byte) = (Vec::new(), [0u8; 1]);
                while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte).await.unwrap_or(0) == 1 { request.push(byte[0]); }
                let request = String::from_utf8_lossy(&request).to_ascii_lowercase();
                let _ = opened_tx.send(request.lines().find_map(|line| line.strip_prefix("last-event-id:")).map(|v| v.trim().to_owned())).await;
                let body = "event: message\ndata: {\"id\":\"2\",\"kind\":\"assistant_msg\",\"text\":\"b\"}\nid: s:20\n\n";
                let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n{body}").as_bytes()).await;
                held.push(stream);
            }
        });
        let api = Api::new(&address, "owner").unwrap();
        let (tx, rx) = async_channel::bounded(16);
        let stream = tokio::spawn(run(api.clone(), Some("s".into()), tx));
        let next = async || tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.expect("o stream travou").expect("o stream acabou");
        assert!(matches!(next().await, Update::Online));
        let Update::Frame(frame) = next().await else { panic!("esperava o quadro da conversa") };
        assert_eq!(opened.recv().await.unwrap(), None);
        // A troca de rota chega antes de a interface responder pelo quadro que já recebeu.
        super::super::route::reroute(&api.identity());
        for _ in 0..20 { tokio::task::yield_now().await; }
        let _ = frame.applied.send(true);
        let reopened = tokio::time::timeout(Duration::from_secs(10), opened.recv()).await.expect("o stream não reabriu").unwrap();
        stream.abort();
        server.abort();
        assert_eq!(reopened.as_deref(), Some("s:20"), "o quadro aplicado não volta na reabertura");
    }

    #[tokio::test]
    async fn an_unreadable_message_becomes_a_notice_and_the_cursor_moves_past_it() {
        let api = Api::new("http://127.0.0.1:1", "").unwrap();
        let (mut wire_id, mut pinged, mut started) = (String::new(), true, true);
        for (data, id) in [(r#"{"id":"2","kind":"tool_use","text":{"novo":1}}"#, "2"), ("{\"id\":", "unreadable-s:20")] {
            wire_id.clear();
            let item = eventsource_stream::Event { event: "message".into(), data: data.into(), id: "s:20".into(), retry: None };
            let (shown, cursor) = parse_item(&api, Some("s"), &item, &mut wire_id, &mut pinged, &mut started).ok().unwrap();
            let shown: ChatEvent = serde_json::from_value(shown).unwrap();
            assert_eq!((shown.kind.as_str(), shown.id.as_str()), ("notice", id));
            assert_eq!(cursor.as_deref(), Some("s:20"), "a reabertura não a pede de novo");
        }
    }

    #[tokio::test]
    async fn chat_burst_coalesces_consecutive_frames_and_keeps_reset_isolated() {
        let payload = concat!(
            "event: message\ndata: {\"id\":\"1\",\"kind\":\"user_msg\",\"text\":\"a\"}\nid: s:10\n\n",
            "event: message\ndata: {\"id\":\"2\",\"kind\":\"assistant_msg\",\"text\":\"b\"}\nid: s:20\n\n",
            "event: reset\ndata: {}\n\n",
            "event: message\ndata: {\"id\":\"3\",\"kind\":\"assistant_msg\",\"text\":\"c\"}\nid: s:30\n\n",
        );
        let chunks: Vec<Result<Vec<u8>, std::io::Error>> = vec![Ok(payload.as_bytes().to_vec())];
        let mut events = futures::stream::iter(chunks).eventsource();
        let api = Api::new("http://127.0.0.1:1", "").unwrap();
        let (mut wire_id, mut pinged, mut started) = (String::new(), true, true);
        let first = events.next().await.unwrap().unwrap();
        let (data, mut batch_cursor) = parse_item(&api, Some("s"), &first, &mut wire_id, &mut pinged, &mut started).unwrap();
        let mut frames = vec![Wire { event: first.event, data, id: first.id }];
        let mut pending = None;
        while frames.len() < BATCH_MAX {
            let Some(next_res) = events.next().now_or_never() else { break };
            match next_res {
                Some(Ok(next_item)) if next_item.event != "reset" => {
                    let (next_data, next_cursor) = parse_item(&api, Some("s"), &next_item, &mut wire_id, &mut pinged, &mut started).unwrap();
                    if next_cursor.is_some() { batch_cursor = next_cursor; }
                    frames.push(Wire { event: next_item.event, data: next_data, id: next_item.id });
                }
                other => { pending = Some(other); break; }
            }
        }
        assert_eq!(frames.len(), 2, "duas mensagens consecutivas vão num lote só");
        assert_eq!(batch_cursor.as_deref(), Some("s:20"));
        assert!(matches!(pending, Some(Some(Ok(ev))) if ev.event == "reset"), "reset fica isolado na próxima rodada");
    }
}
