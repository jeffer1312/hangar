use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode};

use hangar_telemetry::Telemetry;
use hangar_telemetry::events::{MessageSource, SenderOrigin};

use crate::routes::AppState;
use crate::telemetry_hooks::{count_message_accepted, eligible_request, message_epoch};

const HEADER: &str = "x-hangar-message-source";

tokio::task_local! { static MESSAGE: MessageContext; }

/// Sem escopo, uma rota pode verificar o dono. Escopo vazio exclui até o pedido sintético.
#[derive(Clone, Copy, Default)]
pub(crate) struct MessageContext(Option<(u64, MessageSource)>);

impl MessageContext {
    /// Para o envio interno cuja autoria já foi verificada, inclusive pelo MCP.
    pub(crate) fn authorized(st: &AppState, source: MessageSource) -> Self {
        Self(message_epoch(st.telemetry.as_deref()).map(|epoch| (epoch, source)))
    }

    pub(crate) fn request(st: &AppState, req: &Request, owner: bool) -> Self {
        if !owner || crate::telemetry_routes::guest(req) { return Self::default(); }
        if let Some(scoped) = Self::scoped() {
            return if scoped.enabled() && declared_source(req.headers()).is_some() { scoped } else { Self::default() };
        }
        if !eligible_request(req) { return Self::default(); }
        let Some(epoch) = message_epoch(st.counting()) else { return Self::default() };
        Self(declared_source(req.headers()).map(|source| (epoch, source)))
    }

    pub(crate) fn scoped() -> Option<Self> { MESSAGE.try_with(|context| *context).ok() }

    pub(crate) fn current() -> Self { Self::scoped().unwrap_or_default() }

    pub(crate) async fn scope<F: Future>(self, send: F) -> F::Output {
        MESSAGE.scope(self, send).await
    }

    pub(crate) fn with_source(self, source: MessageSource) -> Self {
        Self(self.0.map(|(epoch, _)| (epoch, source)))
    }

    pub(crate) fn remote_notice(self) -> Self {
        if matches!(self.0, Some((_, MessageSource::Unknown))) { return Self::default(); }
        self.with_source(MessageSource::Hangar)
    }

    pub(crate) fn wire_source(self) -> &'static str {
        self.0.map_or("excluded", |(_, source)| source.as_str())
    }

    pub(crate) fn accepted(self, st: &AppState, provider: &str, terminal: bool, steer: bool) {
        self.record(st.telemetry.as_deref(), provider, terminal, steer, None);
    }

    pub(super) fn on_success(self, st: &AppState, provider: &str, terminal: bool, steer: bool, status: StatusCode) {
        if status.is_success() { self.accepted(st, provider, terminal, steer); }
    }

    pub(super) fn enabled(self) -> bool { self.0.is_some() }

    pub(super) fn epoch(self) -> Option<u64> { self.0.map(|(epoch, _)| epoch) }

    pub(crate) fn since(self, epoch: Option<u64>) -> Self {
        if self.epoch() == epoch { self } else { Self::default() }
    }

    pub(super) fn record(self, telemetry: Option<&Telemetry>, provider: &str, terminal: bool, steer: bool, origin: Option<SenderOrigin>) {
        let Some((epoch, source)) = self.0 else { return };
        let (provider, surface) = super::input::wire_session(provider, terminal);
        count_message_accepted(telemetry, Some(epoch), source, provider, surface, steer, origin);
    }

    pub(crate) fn automation(st: &AppState, owner: bool) -> Self {
        if !owner { return Self::default(); }
        if let Some(message) = Self::scoped() { return message.with_source(MessageSource::Hangar); }
        Self(message_epoch(st.counting()).map(|epoch| (epoch, MessageSource::Hangar)))
    }

    /// Em sessão compartilhada, quem iniciou o turno interrompido pode ser o convidado.
    pub(crate) fn session_automation(st: &AppState, name: &str) -> Self {
        let message = Self::automation(st, true);
        if message.enabled() && crate::telemetry_hooks::terminal::owner_in(st, name) { message } else { Self::default() }
    }
}

/// Uma ponte HTTP pode juntar cabeçalhos repetidos numa só linha.
pub(crate) fn declared_source(headers: &HeaderMap) -> Option<MessageSource> {
    let mut source = None;
    for header in headers.get_all(HEADER) {
        for value in header.to_str().unwrap_or_default().split(',').map(str::trim) {
            if value == "excluded" { return None; }
            let next = MessageSource::parse(value).unwrap_or(MessageSource::Unknown);
            source = Some(match source {
                Some(previous) if previous != next => MessageSource::Unknown,
                _ => next,
            });
        }
    }
    Some(source.unwrap_or(MessageSource::Unknown))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_source_loop_consent_must_cover_the_body_read() {
        let current = MessageContext(Some((2, MessageSource::Person)));
        assert_eq!(current.since(Some(1)).wire_source(), "excluded");
        assert_eq!(current.since(None).wire_source(), "excluded");
        assert_eq!(current.since(Some(2)).wire_source(), "person");
        assert_eq!(MessageContext::default().since(Some(2)).wire_source(), "excluded");
    }

    #[test]
    fn message_source_remote_notice_requires_proven_origin() {
        assert_eq!(MessageContext::default().remote_notice().wire_source(), "excluded");
        let unknown = MessageContext(Some((1, MessageSource::Unknown)));
        assert_eq!(unknown.remote_notice().wire_source(), "excluded");
        assert_eq!(unknown.with_source(MessageSource::Agent).remote_notice().wire_source(), "hangar");
    }

    #[test]
    fn message_source_input_header_is_closed_and_exclusion_wins() {
        let source = |values: &[&str]| {
            let mut headers = HeaderMap::new();
            for value in values {
                headers.append(HEADER, value.parse().unwrap());
            }
            declared_source(&headers)
        };
        assert_eq!(source(&["person"]), Some(MessageSource::Person));
        assert_eq!(source(&["agent"]), Some(MessageSource::Agent));
        assert_eq!(source(&["hangar"]), Some(MessageSource::Hangar));
        assert_eq!(source(&[]), Some(MessageSource::Unknown));
        assert_eq!(source(&["future"]), Some(MessageSource::Unknown));
        assert_eq!(source(&["agent", "person"]), Some(MessageSource::Unknown));
        assert_eq!(source(&["person", "excluded"]), None);
        assert_eq!(source(&["excluded, person"]), None);
    }

    #[tokio::test]
    async fn message_source_input_header_does_not_authorize_a_guest_or_synthetic_request() {
        let home = tempfile::tempdir().unwrap();
        let st = crate::telemetry_hooks::test_state(home.path(), true);
        let mut req = Request::builder().header(HEADER, "person").body(axum::body::Body::empty()).unwrap();
        assert!(!MessageContext::request(&st, &req, false).enabled());
        req.headers_mut().insert("x-hangar-guest", "1".parse().unwrap());
        assert!(!MessageContext::request(&st, &req, true).enabled());
        req.headers_mut().remove("x-hangar-guest");
        req.extensions_mut().insert(crate::telemetry_hooks::NoTelemetry);
        assert!(!MessageContext::request(&st, &req, true).enabled());
        let agent = MessageContext::authorized(&st, MessageSource::Agent);
        agent.scope(async {
            assert_eq!(MessageContext::request(&st, &req, true).wire_source(), "agent");
            req.headers_mut().append(HEADER, "excluded".parse().unwrap());
            assert!(!MessageContext::request(&st, &req, true).enabled());
        }).await;
        assert!(MessageContext::scoped().is_none());
    }
}
