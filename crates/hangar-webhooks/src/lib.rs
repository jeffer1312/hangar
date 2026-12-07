//! Webhooks pelo Hangar Connect: pontes HTTP com URL pública fixa repassando para portas locais,
//! fora de `hangar_auth`, com inspetor em memória (SSE) e reenvio.
#![forbid(unsafe_code)]

mod ip;
mod model;
mod proxy;
mod store;

pub use ip::{IpRule, parse_ip_rule};
pub use model::{
    CAPTURE_BODY_LIMIT, CapturedRequest, CreateWebhook, DEFAULT_MAX_BODY_BYTES, HARD_MAX_BODY_BYTES,
    RING_CAPACITY, UpdateWebhook, WEBHOOK_PORT, WebhookError, WebhookScope, WebhookView,
};
pub use proxy::router;
pub use store::Webhooks;
