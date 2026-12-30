//! Agendamentos duráveis do dono e dos convidados com login; o host liga a abertura e a entrada das sessões.
#![forbid(unsafe_code)]

mod card;
mod deliveries;
mod dispatcher;
mod engine;
mod model;
mod schedule;
mod store;
pub mod webhook;

pub use card::CardFields;
pub use deliveries::{Arrival, DeliveryRow, Dropped, Endpoint, EndpointRow, GithubHook};
pub use dispatcher::{DispatchHandle, Dispatcher};
pub use engine::{Clock, Engine, Host, HostFuture, SystemClock};
pub use model::{Attempt, Error, Outcome, Status, Target, Task, TaskInput, TaskPatch, Unreadable, Visibility};
pub use schedule::{Schedule, next_run, zone_or_utc};
pub use store::Store;
