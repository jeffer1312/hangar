//! Liga a busca e o Arquivo (`hangar-search`) às sessões, às contas, aos convidados e ao `claude -p`
//! deste servidor.
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::Request;
use axum::http::Method;
use axum::response::Response;
use hangar_api::chat::ChatEvent;
use hangar_core::account_env::AccountEnvironment;
use hangar_core::diag::DiagClient;
use serde_json::Value;

use crate::login_guests::gate::Login;
use crate::login_guests::store;
use crate::routes::{AppState, gate, pass};
use crate::search::host::{Admitted, Agents, BoxFuture, Guest, Host, LiveSession, Machine, Records};
use crate::session_open::archive::ServerRecords;
use crate::speech::history::transfer_history as transfer;

impl Records for ServerRecords {
    fn thread_phase(&self, home: &Path, codex_home: &Path, thread: &str) -> Result<Option<String>, String> {
        crate::list::local_transfers::thread_phase(home, &codex_home.to_string_lossy(), thread)
    }
    fn native_record(&self, home: &Path, provider: &str, thread: &str) -> io::Result<Option<Value>> {
        transfer::native_record(home, provider, thread)
    }
    fn archive_record(&self, home: &Path, codex_home: &Path, thread: &str) -> io::Result<Option<Value>> {
        transfer::archive_record(home, codex_home, thread)
    }
    fn load_record(&self, home: &Path, id: &str) -> io::Result<Option<Value>> { transfer::load_record(home, id) }
    fn verify_boundary(&self, record: &Value, path: &Path, owner_home: &Path) -> io::Result<()> {
        transfer::verify_boundary(record, path, owner_home)
    }
    fn archived_history(&self, record: &Value, path: &Path, owner_home: &Path) -> io::Result<Vec<ChatEvent>> {
        transfer::archived_history(record, path, owner_home)
    }
    fn archived_claude_tail(&self, record: &Value, path: &Path, home: &Path, limit: usize) -> io::Result<Vec<ChatEvent>> {
        transfer::archived_claude_tail(record, path, home, limit)
    }
    fn historical_image(&self, record: &Value, event_id: &str, index: i64) -> io::Result<Option<(Vec<u8>, String)>> {
        transfer::historical_image(record, event_id, index)
    }
    fn pi_account(&self, env: &AccountEnvironment, provider: &str) -> Option<String> {
        crate::provider_accounts::pi_account(env, Some(provider))
    }
    fn kimi_account(&self, env: &AccountEnvironment) -> Option<String> { crate::provider_accounts::kimi_account(env) }
    fn transcripts_changed(&self, paths: &[PathBuf]) { crate::telemetry_hooks::terminal::changed(paths) }
}

/// As conversas dos outros agentes em `env`, com os registros lidos por este servidor.
pub fn agents(env: &AccountEnvironment) -> Agents { Agents { env: env.clone(), records: Arc::new(ServerRecords) } }

impl AppState {
    /// A máquina como o Arquivo a lê agora.
    pub(crate) fn archive_machine(&self) -> Machine {
        Machine { agents: agents(&self.accounts.env), hangar_dir: self.hangar_dir.clone(), index: self.search.clone() }
    }

    /// O servidor no papel de `Host` das rotas da busca e do Arquivo.
    pub(crate) fn search_host(self: &Arc<Self>) -> Arc<dyn Host> { Arc::new(ServerHost(self.clone())) }
}

struct LoginGuest { guest: store::Guest, store: Arc<store::Store> }

impl Guest for LoginGuest {
    fn root(&self) -> &Path { &self.guest.root }
    fn sees(&self, session: &str) -> bool { self.store.visible(Some(&self.guest), session, None) }
    fn private_conversation(&self, sid: &str) -> bool { self.store.private_conversation(sid) }
}

struct ServerHost(Arc<AppState>);

impl Host for ServerHost {
    fn machine(&self) -> Machine { self.0.archive_machine() }

    fn diag(&self) -> DiagClient { self.0.diag.clone() }

    fn admit(&self, peer: SocketAddr, req: Request, method: Method) -> BoxFuture<'_, Result<Admitted, Response>> {
        let st = &self.0;
        Box::pin(async move {
            let (forward, owner) = gate(st, peer, &req).await.map_err(crate::auth::unavailable)?;
            let guest = if owner { None } else { req.extensions().get::<Login>().map(|login| login.guest.clone()) };
            if (!owner && guest.is_none()) || req.method() != method { return Err(pass(st, req, &forward).await); }
            let guest = guest.map(|guest| Arc::new(LoginGuest { guest, store: st.login_guests.store.clone() }) as Arc<dyn Guest>);
            Ok(Admitted { req, guest })
        })
    }

    fn live_sessions(&self) -> BoxFuture<'_, Result<Vec<LiveSession>, &'static str>> {
        Box::pin(async move {
            let produced = self.0.list.snapshot().await.map_err(|e| e.code)?;
            Ok(produced.rows.iter()
                .filter_map(|row| Some(LiveSession { jsonl: row.jsonl.clone()?, name: row.name.clone() }))
                .collect::<Vec<_>>())
        })
    }

    fn automations(&self) -> Result<bool, &'static str> { crate::loops::automations(&self.0) }

    fn ask<'a>(&'a self, prompt: &'a str) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            match &self.0.claude_p {
                Some(runner) => crate::claude_p::claude_p(prompt, runner.as_ref()).await,
                None => crate::claude_p::claude_p(prompt, &cli(&self.0)).await,
            }
        })
    }
}

/// O `claude` do servidor, com a ponte das contas para ler as cotas. Sem ponte tudo vai para a conta
/// padrão: a falha vai ao diário quando começa.
fn cli(st: &AppState) -> crate::claude_p::Cli {
    let bridge = match crate::accounts::http::bridge(st) {
        Ok(bridge) => { st.search.recovered("busca.ponte_contas_falhou", ""); Some(bridge) }
        Err(e) => {
            st.search.report_once("busca.ponte_contas_falhou", "", || format!("{}: {}", e.code, e.message));
            None
        }
    };
    crate::claude_p::Cli { accounts: st.accounts.clone(), bridge }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A busca do convidado confia nesta resposta: ela sai do cadastro ligado à memória do dono.
    #[test]
    fn login_guest_hides_the_conversation_that_received_the_owner_memory() {
        let temp = tempfile::tempdir().unwrap();
        let hangar = temp.path().join(".hangar");
        let store = Arc::new(store::Store::new(temp.path().join("guests.json")));
        store.bind_memory(hangar.clone());
        let guest = LoginGuest { store, guest: store::Guest { id: "ana".into(), name: "ana".into(), root: temp.path().into(),
            sees_owner: false, owner_sees: false, asks_approval: false } };
        let sid = "00000000-0000-4000-8000-000000000003";
        assert!(!guest.private_conversation(sid));
        hangar_memory::settings::set(&hangar, true).unwrap();
        hangar_memory::privacy::disclose(&hangar, hangar_memory::privacy::Identity { name: "chat", life: "k:one", key: None, sid: Some(sid) }).unwrap();
        assert!(guest.private_conversation(sid));
        assert!(!guest.private_conversation("00000000-0000-4000-8000-000000000004"));
    }

    #[tokio::test]
    async fn bridge_failure_reaches_the_diary_once() {
        // Sem a ponte as cotas não são lidas e tudo vai para a conta padrão: isso não pode ser calado.
        if crate::config::Config::runtime_instance().is_ok_and(|i| i.is_some()) { return; }
        let dir = tempfile::tempdir().unwrap();
        let mut st = AppState::new(crate::config::Config { listen: "127.0.0.1:0".parse().unwrap(),
            auth_token: "dono".into(), internal_secret: "interno".into(), log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1") });
        let reports = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let diary = reports.clone();
        st.search = crate::search::Index::new(dir.path(), std::sync::Arc::new(|| Ok(Vec::new())),
            std::sync::Arc::new(move |code, detail| diary.lock().unwrap().push((code, detail))), Default::default());
        assert!(cli(&st).bridge.is_none());
        assert!(cli(&st).bridge.is_none());
        let got: Vec<_> = reports.lock().unwrap().iter().map(|(c, _)| *c).collect();
        assert_eq!(got, ["busca.ponte_contas_falhou"]);
    }

    #[test]
    fn kill_switch_reads_cp_automations_from_the_environment() {
        // ASK-05: sem `runtime-config.json`, `CP_AUTOMATIONS=0` desliga; o arquivo vence o ambiente.
        let dir = tempfile::tempdir().unwrap();
        let read = |env: &[(&str, &str)]| crate::push::watch::Settings::read(dir.path(),
            &env.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()).automations;
        assert!(read(&[]));
        assert!(!read(&[("CP_AUTOMATIONS", "0")]));
        std::fs::write(dir.path().join("runtime-config.json"), r#"{"automations": true}"#).unwrap();
        assert!(read(&[("CP_AUTOMATIONS", "0")]));
    }
}
