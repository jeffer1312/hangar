//! O aceite de mensagem na fila, contado só com a coleta autorizada antes do envio.
use hangar_telemetry::Telemetry;
use hangar_telemetry::events::{Dims, Event, MessageSource, Provider, SenderOrigin, Surface};

/// Capture antes do envio, só com a telemetria autorizada para a operação.
pub fn message_epoch(telemetry: Option<&Telemetry>) -> Option<u64> {
    let telemetry = telemetry?;
    let epoch = telemetry.consent_epoch();
    telemetry.enabled().then_some(epoch)
}

/// O aceite da fila já conta. Entregas e confirmações posteriores não passam aqui.
pub fn count_message_accepted(
    telemetry: Option<&Telemetry>, epoch: Option<u64>, source: MessageSource,
    provider: Provider, surface: Surface, steer: bool, origin: Option<SenderOrigin>,
) {
    let (Some(telemetry), Some(epoch)) = (telemetry, epoch) else { return };
    let mut dims = Dims::new().with("provider", provider).with("surface", surface).with("steer", steer).with("sent_by", source);
    if let Some(origin) = origin { dims = dims.with("origin", origin); }
    telemetry.count_in(epoch, Event::MessageSent, dims, 1);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn message_source_consent() {
        let home = tempfile::tempdir().unwrap();
        let now = chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let telemetry = Telemetry::for_test(home.path(), Arc::new(move || now));
        let consent = |enabled| assert!(telemetry.set_consent(enabled).unwrap().is_none());
        let accept = |epoch, source, origin| {
            count_message_accepted(Some(&telemetry), epoch, source, Provider::Codex, Surface::Headless, true, origin);
        };
        consent(true);
        let previous = message_epoch(Some(&telemetry)).unwrap();
        consent(false);
        let disabled = message_epoch(Some(&telemetry));
        consent(true);
        accept(Some(previous), MessageSource::Person, Some(SenderOrigin::Person));
        assert!(telemetry.counters().is_empty(), "envio anterior à revogação");
        assert_eq!(disabled, None);
        accept(disabled, MessageSource::Hangar, None);
        accept(message_epoch(None), MessageSource::Unknown, None);
        assert!(telemetry.counters().is_empty(), "sem coleta ou permissão");

        let epoch = message_epoch(Some(&telemetry));
        accept(epoch, MessageSource::Unknown, None);
        assert_eq!(serde_json::to_value(telemetry.counters()).unwrap(), serde_json::json!([{
            "event": "message_sent", "count": 1,
            "dims": {"provider": "codex", "surface": "headless", "steer": "true", "sent_by": "unknown"}
        }]));
        accept(epoch, MessageSource::Agent, Some(SenderOrigin::Session));
        let counters = telemetry.counters();
        assert_eq!(counters.len(), 2);
        let agent = counters.iter().find(|c| c.dims["sent_by"] == "agent").unwrap();
        assert_eq!(serde_json::to_value(agent).unwrap(), serde_json::json!({
            "event": "message_sent", "count": 1,
            "dims": {"provider": "codex", "surface": "headless", "steer": "true", "sent_by": "agent", "origin": "session"}
        }));
    }
}
