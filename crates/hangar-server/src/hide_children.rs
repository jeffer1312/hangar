//! A escolha de esconder as sessões filhas: a rota do dono, a fonte do evento `hide_children` da lista e a entrega às
//! outras máquinas dele. O arquivo e a regra de qual escolha vence são do crate `hangar-hide-children`.
use axum::{body::to_bytes, extract::{ConnectInfo, Request, State}, http::{Method, StatusCode}, response::Response};
use hangar_hide_children::{Choice, Source};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashSet, net::SocketAddr, path::PathBuf, sync::{Arc, Mutex, OnceLock, atomic::{AtomicBool, Ordering}}, time::Duration};
use tokio::sync::Notify;
use crate::{groups::peers::PeerError, routes::{AppState, gate}, session_write::{detail_body, json_response}};

const PATH: &str = "/api/hide-children";
/// A cada volta todas recebem de novo: a que estava desligada e a reinstalada ficam em dia, e a igual não grava nada.
const RETRY: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Save {
    enabled: bool,
    #[serde(default)]
    if_absent: bool,
    /// O maior carimbo que o aparelho já viu.
    #[serde(default)]
    known: i64,
    /// Só quando quem manda é outra máquina, repassando a escolha.
    #[serde(default)]
    version: Option<Version>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Version { stamp: i64, origin: String }

/// `stamp` 0: ninguém escolheu ainda.
fn body(choice: Option<&Choice>) -> Value {
    json!({"enabled": choice.is_some_and(|c| c.enabled), "stamp": choice.map_or(0, |c| c.stamp), "origin": choice.map_or("", |c| &c.origin)})
}

fn failure(status: StatusCode, code: &str, message: &str) -> Response {
    json_response(status, detail_body(code, message, json!({})))
}

/// Fonte do evento da lista. A rota e a entrega gravam no arquivo só por `save`, que publica aqui.
#[derive(Default)]
pub struct Feed {
    home: OnceLock<PathBuf>,
    json: Mutex<Option<Arc<str>>>,
    pub(crate) changed: Notify,
    /// Acorda a entrega às outras máquinas.
    wake: Notify,
    /// Gravação e publicação juntas: dois PUTs seguidos nunca publicam a escolha velha por último.
    writing: Mutex<()>,
    unreadable: AtomicBool,
}

impl Feed {
    pub fn bind(&self, home: PathBuf) { let _ = self.home.set(home); }

    /// O JSON do evento; a primeira leitura vem do arquivo. `None`: sem pasta ligada ou arquivo ilegível.
    pub(crate) async fn read(&self) -> Option<Arc<str>> {
        if let Some(json) = self.json.lock().unwrap_or_else(|e| e.into_inner()).clone() { return Some(json); }
        let home = self.home.get()?.clone();
        match tokio::task::spawn_blocking(move || hangar_hide_children::load(&home)).await {
            // Um PUT publicado durante a leitura vence: a escolha lida aqui pode ser a de antes dele.
            Ok(Ok(choice)) => {
                let mut json = self.json.lock().unwrap_or_else(|e| e.into_inner());
                Some(json.get_or_insert_with(|| body(choice.as_ref()).to_string().into()).clone())
            }
            failed => {
                if !self.unreadable.swap(true, Ordering::Relaxed) {
                    tracing::warn!(code = "hide_children_unreadable", ?failed, "escolha de esconder as filhas ilegível; os aparelhos ficam com a que têm");
                }
                None
            }
        }
    }

    fn save(&self, write: impl FnOnce() -> std::io::Result<Choice>) -> std::io::Result<Choice> {
        let _writing = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        let choice = write()?;
        self.publish(&choice);
        Ok(choice)
    }

    fn publish(&self, choice: &Choice) {
        let next: Arc<str> = body(Some(choice)).to_string().into();
        let mut json = self.json.lock().unwrap_or_else(|e| e.into_inner());
        if json.as_ref() == Some(&next) { return; }
        *json = Some(next);
        drop(json);
        self.changed.notify_one();
        self.wake.notify_one();
    }
}

pub async fn handle(State(state): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    if !(match gate(&state, peer, &request).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) }).1 {
        return failure(StatusCode::FORBIDDEN, "hide_children_owner_only", "só o dono pode ler ou alterar esta escolha");
    }
    let save = if request.method() == Method::PUT {
        let parsed = to_bytes(request.into_body(), 4 * 1024).await.ok().and_then(|raw| serde_json::from_slice::<Save>(&raw).ok());
        let Some(save) = parsed else {
            return failure(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", "escolha inválida");
        };
        Some(save)
    } else { None };
    let home = state.accounts.env.home.to_path_buf();
    let writer = state.clone();
    // Gravar e publicar na mesma tarefa, sob a trava: se o cliente cair no meio, ela ainda termina.
    let done = tokio::task::spawn_blocking(move || match save {
        Some(Save { enabled, if_absent, known, version }) => writer.list.hide_children.save(|| match version {
            Some(Version { stamp, origin }) => hangar_hide_children::receive(&home, Choice { enabled, stamp, origin }),
            None => {
                let source = if if_absent { Source::Kept } else { Source::Made { known } };
                hangar_hide_children::choose(&home, &writer.current_server_id(), enabled, source, chrono::Utc::now().timestamp_millis())
            }
        }).map(Some),
        None => hangar_hide_children::load(&home),
    }).await;
    match done {
        Ok(Ok(choice)) => json_response(StatusCode::OK, body(choice.as_ref())),
        failed => {
            tracing::warn!(code = "hide_children_unavailable", ?failed, "falha ao ler ou gravar a escolha de esconder as filhas");
            failure(StatusCode::INTERNAL_SERVER_ERROR, "hide_children_unavailable", "não foi possível ler ou guardar esta escolha")
        }
    }
}

/// As recusas já avisadas de cada máquina, para não repetir o aviso a cada volta.
#[derive(Default)]
struct Delivery { reported: HashSet<(String, &'static str)> }

impl Delivery {
    /// Máquina desligada ou ainda sem a rota é comum e só espera a próxima volta; outra recusa aparece uma vez.
    fn failed(&mut self, peer: &str, error: &PeerError) {
        if error.is_transport() || error.missing_route() {
            tracing::debug!(peer, code = error.code(), "Escolha de esconder as filhas ainda não entregue");
        } else if self.reported.insert((peer.to_owned(), error.code())) {
            tracing::warn!(code = "hide_children_not_delivered", peer, cause = error.code(), "outra máquina recusou a escolha de esconder as filhas");
        }
    }
}

pub(crate) fn spawn(st: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut delivery = Delivery::default();
        loop {
            tokio::select! {
                result = push(&st, &mut delivery) => if let Err(error) = result {
                    tracing::debug!(%error, "Escolha de esconder as filhas ilegível na entrega");
                },
                // Escolha nova no meio da entrega: não espera a máquina que demora a responder.
                () = st.list.hide_children.wake.notified() => continue,
            }
            tokio::select! {
                () = tokio::time::sleep(RETRY) => {}
                () = st.list.hide_children.wake.notified() => {}
            }
        }
    })
}

/// Entrega a escolha em vigor a cada máquina do dono, e a que recebe também repassa. A resposta traz a que vale lá: mais
/// nova, entra aqui, porque aquela máquina pode não alcançar esta.
async fn push(st: &Arc<AppState>, delivery: &mut Delivery) -> std::io::Result<()> {
    let home = st.accounts.env.home.to_path_buf();
    let Some(choice) = tokio::task::spawn_blocking(move || hangar_hide_children::load(&home))
        .await.map_err(std::io::Error::other)?? else { return Ok(()) };
    let save = json!({"enabled": choice.enabled, "version": {"stamp": choice.stamp, "origin": choice.origin}});
    let machine = st.current_server_id();
    let mut peers = st.peers.enabled_ids();
    peers.retain(|id| *id != machine);
    let save = &save;
    let sent = peers.into_iter()
        .map(|id| async move { let reply = st.peers.call(&id, reqwest::Method::PUT, PATH, Some(save)).await; (id, reply) });
    for (id, reply) in futures_util::future::join_all(sent).await {
        match reply {
            Ok(reply) => {
                delivery.reported.retain(|(peer, _)| *peer != id);
                let theirs = reply.and_then(|reply| serde_json::from_value::<Choice>(reply).ok());
                if let Some(theirs) = theirs.filter(|theirs| *theirs != choice) {
                    let st = st.clone();
                    let saved = tokio::task::spawn_blocking(move || {
                        let home = st.accounts.env.home.to_path_buf();
                        st.list.hide_children.save(|| hangar_hide_children::receive(&home, theirs))
                    }).await;
                    if !matches!(saved, Ok(Ok(_))) {
                        tracing::warn!(code = "hide_children_unavailable", ?saved, "falha ao gravar a escolha de esconder as filhas vinda de outra máquina");
                    }
                }
            }
            Err(error) => delivery.failed(&id, &error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{accounts::environment::AccountEnvironment, groups::peers::{PeerBook, PeerClient}};

    struct Machine { home: tempfile::TempDir, st: Arc<AppState>, address: SocketAddr, _server: crate::AbortOnDrop }

    impl Machine {
        async fn new(id: &str) -> Self {
            let home = tempfile::tempdir().unwrap();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let mut st = AppState::new(crate::config::Config {
                listen: address, internal_secret: "interno".into(), auth_token: "dono".into(), log_path: None,
                trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
            });
            let path = home.path().to_str().unwrap();
            st.accounts.env = AccountEnvironment::from_pairs([("HOME", path), ("USERPROFILE", path)]);
            st.peers = Arc::new(PeerClient::new(PeerBook::new(Some(home.path().join("peers.json")))));
            st.set_server_id(id.into());
            let st = Arc::new(st);
            let router = crate::routes::router(st.clone());
            let server = tokio::spawn(async move {
                axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
            });
            Self { home, st, address, _server: crate::AbortOnDrop(server) }
        }

        fn knows(&self, id: &str, address: SocketAddr) {
            let peers = json!({id: {"base_url": format!("http://{address}"), "token": "dono"}});
            std::fs::write(self.home.path().join("peers.json"), peers.to_string()).unwrap();
        }

        fn enabled(&self) -> Option<bool> { hangar_hide_children::load(self.home.path()).unwrap().map(|choice| choice.enabled) }
    }

    async fn reaches(machine: &Machine, enabled: bool) {
        let list = &machine.st.list.hide_children;
        tokio::time::timeout(Duration::from_secs(30), async {
            while machine.enabled() != Some(enabled) { list.changed.notified().await; }
        }).await.expect("a escolha não chegou");
    }

    /// A do meio é a única que as outras duas alcançam: a escolha passa por ela.
    #[tokio::test]
    async fn a_choice_reaches_every_machine_through_the_ones_that_know_them() {
        let (notebook, desktop, vps) = (Machine::new("notebook").await, Machine::new("desktop").await, Machine::new("vps").await);
        notebook.knows("desktop", desktop.address);
        desktop.knows("vps", vps.address);
        let _running = [&notebook, &desktop].map(|machine| crate::AbortOnDrop(spawn(machine.st.clone())));
        for enabled in [true, false] {
            let saved = reqwest::Client::new().put(format!("http://{}{PATH}", notebook.address)).bearer_auth("dono")
                .json(&json!({"enabled": enabled})).send().await.unwrap();
            assert_eq!(saved.status(), 200);
            reaches(&vps, enabled).await;
            let event: Value = serde_json::from_str(&vps.st.list.hide_children.read().await.unwrap()).unwrap();
            assert_eq!(event["enabled"], json!(enabled), "os aparelhos ligados a ela recebem");
        }
    }

    #[tokio::test]
    async fn a_machine_that_was_off_or_was_reinstalled_gets_the_choice_on_a_later_round() {
        let (notebook, vps) = (Machine::new("notebook").await, Machine::new("vps").await);
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
        notebook.knows("vps", closed);
        hangar_hide_children::choose(notebook.home.path(), "notebook", true, Source::Made { known: 0 }, 500).unwrap();
        let mut delivery = Delivery::default();
        push(&notebook.st, &mut delivery).await.unwrap();
        assert_eq!(vps.enabled(), None);
        notebook.knows("vps", vps.address);
        push(&notebook.st, &mut delivery).await.unwrap();
        assert_eq!(vps.enabled(), Some(true));
        std::fs::remove_file(hangar_hide_children::path(vps.home.path())).unwrap();
        push(&notebook.st, &mut delivery).await.unwrap();
        assert_eq!(vps.enabled(), Some(true));
    }

    #[tokio::test]
    async fn a_newer_choice_comes_back_from_a_machine_that_cannot_reach_this_one() {
        let (notebook, vps) = (Machine::new("notebook").await, Machine::new("vps").await);
        notebook.knows("vps", vps.address);
        hangar_hide_children::choose(notebook.home.path(), "notebook", true, Source::Made { known: 0 }, 500).unwrap();
        hangar_hide_children::choose(vps.home.path(), "vps", false, Source::Made { known: 0 }, 900).unwrap();
        push(&notebook.st, &mut Delivery::default()).await.unwrap();
        assert_eq!((notebook.enabled(), vps.enabled()), (Some(false), Some(false)));
    }
}
