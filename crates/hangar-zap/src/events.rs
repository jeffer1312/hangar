//! O fluxo SSE de `GET /eventos` em eventos tipados.

use std::fmt::Display;

use eventsource_stream::Eventsource as _;
use futures_util::{Stream, StreamExt as _};

use crate::client::ZapError;
use crate::types::ZapEvent;

/// Os eventos do corpo SSE, que chega em pedaços de qualquer tamanho.
pub(crate) fn decode<S, B, E>(body: S) -> impl Stream<Item = Result<ZapEvent, ZapError>>
where
    S: Stream<Item = Result<B, E>>,
    B: AsRef<[u8]>,
    E: Display,
{
    body.eventsource().map(|item| match item {
        Ok(event) => Ok(ZapEvent::parse(&event.event, &event.data)),
        Err(error) => Err(ZapError::Protocol(error.to_string())),
    })
}

#[cfg(test)]
mod tests {
    use futures_util::stream;

    use super::*;
    use crate::types::ChatMessage;

    #[tokio::test]
    async fn frame_split_across_two_reads_is_one_event() {
        let chunks: Vec<Result<&[u8], std::io::Error>> = vec![
            Ok(b": conectado\n\nevent: mensa"),
            Ok(b"gem\ndata: {\"seq\":7,\"conversa\":\"5511999990012@s.whatsapp.net\",\"tex"),
            Ok(b"to\":\"oi\"}\n\nevent: recarregar\ndata: {}\n\n"),
        ];
        let events: Vec<ZapEvent> = decode(stream::iter(chunks)).map(|e| e.expect("evento")).collect().await;
        let expected = ChatMessage {
            seq: 7,
            chat: "5511999990012@s.whatsapp.net".to_owned(),
            text: "oi".to_owned(),
            ..ChatMessage::default()
        };
        assert_eq!(events, vec![ZapEvent::Message(Box::new(expected)), ZapEvent::Other("recarregar".to_owned())]);
    }
}
