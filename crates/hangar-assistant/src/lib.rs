//! O Assistente: conversa, cartões, rodadas e configuração guardados em `~/.hangar/assistant/`.
#![forbid(unsafe_code)]

mod dispatcher;
mod done;
mod error;
mod machine;
pub mod media;
mod overview;
pub mod personal;
pub mod prompt;
mod schedule;
mod steps;
mod store;
mod tools;
pub mod zap;

use chrono::{DateTime, SecondsFormat, Utc};

pub use dispatcher::{DispatchHandle, Dispatcher, Host, HostFuture, MESSAGES_MAX, Refused};
pub use done::{done_action, done_text, opened_without_link, proposal_preview};
pub use error::Error;
pub use machine::assistant_here;
pub use schedule::{Next, next_round};
pub use overview::overview;
pub use steps::{LOOK, LOOK_UNDO, reading_source, round_steps};
pub use store::{
    ACTION_CARD_TTL_SECS, BATCH_CARD_MAX, FOLLOWUP_MAX_AGE_SECS, FOLLOWUP_RESUMES_MAX, FollowUp, NEWCOMER_FRESH_SECS, NewFollowUp, Change, JOURNAL_INDEX_MAX, JOURNAL_SEARCH_MAX, JournalEntry,
    JournalIndexItem, JournalKind, JournalPatch, JournalRecord, JournalStatus, OWNER_REQUEST_MAX_AGE_SECS,
    OWNER_REQUEST_WINDOW_LIMIT, OwnerCallGate, PENDING_QUOTE_MAX, Promise, RoundOutcome, Store, Track, card_topic_key, followup_topic_key, hangar_action_topic_key,
    integration_action_topic_key, session_open_topic_key, store_path, validate_card,
};
pub use tools::{HangarToolKind, hangar_tool_kind, help_order_quoted, mentions, order_words, owner_asked};

/// Um instante como o Assistente grava: RFC 3339 em UTC, até o segundo.
#[must_use]
pub fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// Lê um instante RFC 3339 (o `stamp` ou outro fuso); ilegível é `None`.
#[must_use]
pub fn parse_stamp(at: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(at).ok().map(|at| at.with_timezone(&Utc))
}
