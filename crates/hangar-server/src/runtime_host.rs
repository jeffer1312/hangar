//! Liga a abertura das sessões, o runtime e a lista ao que só este servidor tem: a instalação dos agentes, os
//! convites, as tarefas agendadas e os painéis de terminal.
use std::path::Path;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use hangar_api::session::SessionRow;

use crate::accounts::environment::AccountEnvironment;
use crate::harness_setup::{agy_hooks, persona, skills};
use crate::list::bridge::{ListShares, ScheduledRows};
use crate::list::mux::Mux;
use crate::runtime::terminal::OpenPanels;
use crate::session_open::prep::AgentPrep;

struct Installed;

/// O preparo dos agentes pela instalação deste binário.
pub fn agent_prep() -> Arc<dyn AgentPrep> { Arc::new(Installed) }

impl AgentPrep for Installed {
    fn agy_hooks(&self, home: &Path, hooks: &Path) -> Result<bool, String> { agy_hooks::install(home, hooks) }
    fn agy_status_line(&self, env: &AccountEnvironment, account: &hangar_antigravity::Account) -> Result<bool, String> {
        agy_hooks::status_line(&env.home, account, agy_hooks::installed_version(env))
    }
    fn agy_rules(&self, home: &Path) { persona::sync_agy(home); }
    fn kimi_rules(&self, home: &Path, kimi: &Path) { persona::sync_kimi(home, kimi); }
    fn mirror_skills(&self, env: &AccountEnvironment, repo: &Path) -> Vec<(String, String)> {
        skills::rebuild_report(env, repo, false).errors.into_iter().collect()
    }
}

impl OpenPanels for crate::term::Terms {
    fn is_active(&self, name: &str) -> bool { crate::term::Terms::is_active(self, name) }
}

impl ListShares for crate::share::ShareState {
    fn mark(&self, rows: &mut [SessionRow], aside: &mut [SessionRow]) {
        let active = self.store.active_sessions();
        crate::list::facts::mark_shared(rows, &active);
        crate::list::facts::mark_shared(aside, &active);
        crate::list::pair_levels::mark_pair_levels(rows.iter_mut().chain(aside.iter_mut()), self);
    }
    fn life<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Option<String>> { Box::pin(self.lives.life(name, false)) }
}

impl ScheduledRows for crate::scheduled_tasks::Service {
    fn fill<'a>(&'a self, home: &'a Path, mux: &'a Mux, rows: &'a mut [SessionRow]) -> BoxFuture<'a, ()> {
        Box::pin(crate::scheduled_tasks::fill_rows(self, home, mux, rows))
    }
}
