use std::path::PathBuf;

use hangar_telemetry_marks::{Facts, Host};

use crate::routes::AppState;

impl Host for AppState {
    fn owner_session(&self, name: &str) -> bool { super::terminal::owner_in(self, name) }
    fn diary_base(&self) -> Option<PathBuf> { crate::diag::diary_base(self) }
    fn session_facts(&self, name: &str) -> Facts { crate::telemetry_ctx::session(self, name) }
    fn machine_facts(&self) -> Facts { crate::telemetry_ctx::machine(self) }
    fn task_failed(&self) { crate::telemetry_routes::task_failed(&self.diag); }
}
