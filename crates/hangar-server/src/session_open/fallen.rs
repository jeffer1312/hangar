//! Sessões com terminal que saíram do multiplexador sem o fechamento pelo Hangar (`forget`): o `systemd-oomd`
//! que mata o escopo do pane, o pane derrubado junto com o servidor, qualquer morte do agente. Todas viram
//! registro: só deixa de ser reabrível a sessão que o Hangar fechou ou que a pessoa encerrou no próprio agente
//! (`/exit`, que o plugin do Claude avisa no `session.end` com `USER_EXIT`). A causa vem do journal da
//! unidade do pane (`Failed with result`) quando há; sem ela, `terminal_died`.
//!
//! O registro é pelo nome e mora em `fallen_store`. A lista
//! mostra cada um como linha `dead`; o Reabrir volta pelo spec (`restore::reopen`) e o `DELETE` o dispensa.
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use hangar_auto_continue::{Ledger, Source, StopKind};
use serde_json::{Value, json};

pub use super::fallen_store::{
    FILE, Fallen, OOM, OTHER, USER_EXIT, forget_live, get, insert_unless_forgotten, left_by_user, mark_forgotten, note_state,
    remove, rows,
};
pub(crate) use super::fallen_store::remember_provider_switch;
use super::restore::{LiveResume, Resume};
use crate::routes::{AppState, cors};
use crate::session_write::{detail_body, json_response, session_name};

fn answer(headers: &HeaderMap, status: StatusCode, body: Value) -> Response {
    let mut response = json_response(status, body);
    cors(headers, response.headers_mut());
    response
}

/// `POST /api/sessions/{name}/reopen`: a caída volta pelo spec, na conversa em que estava (o mesmo
/// caminho do restore depois do reboot). O registro só sai quando a sessão abriu. `?continue=1` é o
/// "Reabrir e continuar": com o agente de pé, o texto do reboot vai à sessão pelo registro de continuação.
pub async fn reopen_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    let continue_turn = crate::auth::query_param(req.uri().query(), "continue").is_some_and(|v| v == "1");
    let guest = crate::login_guests::gate::login(&req).map(|login| login.guest.clone());
    let owner = match crate::routes::gate(&st, peer, &req).await { Ok((_, owner)) => owner, Err(e) => return crate::auth::unavailable(e) };
    let own = !owner && match session_name(req.uri().path()) { Some(name) => crate::login_guests::gate::owns(&st, guest.as_ref(), &name).await, None => false };
    if !owner && !own { return answer(&headers, StatusCode::FORBIDDEN, detail_body("erro_so_dono", "só o dono reabre a sessão", json!({}))); }
    let guest = guest.filter(|_| own);
    let (Some(name), Some(dirs)) = (session_name(req.uri().path()), st.list.env().dirs.clone()) else {
        return answer(&headers, StatusCode::NOT_FOUND, detail_body("session_not_fallen", "a sessão não está caída", json!({})));
    };
    // A marca antes da leitura: um Dispensar que termine entre as duas não deixa reabrir o registro já tirado.
    let Some(reopening) = Reopening::begin(&name) else {
        return answer(&headers, StatusCode::CONFLICT, detail_body("session_reopening", "a sessão já está reabrindo", json!({"name": name})));
    };
    let Some(fallen) = get(&dirs.home, &name) else {
        return answer(&headers, StatusCode::NOT_FOUND, detail_body("session_not_fallen", "a sessão não está caída", json!({"name": name})));
    };
    if crate::machine_move::guard::blocks(&dirs.home, &name) {
        let busy = crate::machine_move::guard::busy();
        return answer(&headers, StatusCode::CONFLICT, detail_body(&busy.code, &busy.message, json!({"name": name})));
    }
    let lifecycle = crate::auth::query_param(req.uri().query(), "lifecycle_id");
    if !super::orphans::accepts_action(&fallen, lifecycle.as_deref()) {
        let (code, message) = if lifecycle.is_none() {
            ("fallen_lifecycle_missing", "atualize o app para agir nesta sessão caída")
        } else {
            ("fallen_session_changed", "a linha da sessão mudou; atualize a lista")
        };
        return answer(&headers, StatusCode::CONFLICT, detail_body(code, message, json!({})));
    }
    if let Some(guest) = &guest && !crate::login_guests::gate::inside_root(fallen.cwd.as_deref(), &guest.root) {
        return answer(&headers, StatusCode::FORBIDDEN, detail_body("erro_fora_da_pasta", "o convidado só abre sessão dentro da pasta dele", json!({})));
    }
    // Cliente que cai no meio não interrompe a abertura. O mesmo caminho do restore: agente de pé, diário, e o
    // registro só sai no sucesso.
    let mut entry = fallen.entry(&name);
    // Registro de antes da marca do convidado: quem reabre é ele, que o `owns` já conferiu.
    if entry.guest.is_none() { entry.guest = guest.map(|guest| guest.id); }
    let program = st.list.env().capture_program.clone();
    let task = tokio::spawn(async move {
        let _reopening = reopening;
        let host = super::server::ServerHost::new(st.clone()).await;
        let orphan = (fallen.cause == super::orphans::CAUSE).then_some(&fallen);
        // A vida nova continua do convidado dono (`entry.guest`): sem isso a sessão reaberta passaria ao dono.
        if let Err(code) = super::restore::restore_one(&host, &st, &program, &fallen.key, &entry, orphan).await { return Err(code); }
        if !continue_turn { return Ok(None); }
        let continued = match st.auto_continue.get() {
            Some(auto) => continue_after_reopen(&LiveResume(st.as_ref()), &auto.ledger, &entry.name, &fallen).await,
            None => Err("auto_continue_unavailable".to_owned()),
        };
        Ok(Some(continued))
    });
    match task.await {
        Ok(Ok(None)) => answer(&headers, StatusCode::OK, json!({"ok": true})),
        // A sessão voltou mesmo sem o continue: o código diz por que ele não saiu.
        Ok(Ok(Some(continued))) => answer(&headers, StatusCode::OK, match continued {
            Ok(()) => json!({"ok": true, "continued": true}),
            Err(code) => json!({"ok": true, "continued": false, "code": code}),
        }),
        Ok(Err(code)) if code == "erro_nome_em_uso" =>
            answer(&headers, StatusCode::CONFLICT, detail_body(&code, "já existe uma sessão com esse nome", json!({}))),
        Ok(Err(code)) if code == super::restore::ALREADY_OPEN =>
            answer(&headers, StatusCode::CONFLICT, detail_body(&code, "a conversa já está aberta noutra sessão", json!({}))),
        // Reabriu, mas o cadastro não acompanhou: a sessão passou ao dono e o continue não saiu.
        Ok(Err(code)) if code.starts_with("guest_") =>
            answer(&headers, StatusCode::INTERNAL_SERVER_ERROR, detail_body(&code, "a sessão reabriu, mas não ficou com o convidado", json!({}))),
        Ok(Err(code)) if code.starts_with("psmux_orphan_") =>
            answer(&headers, StatusCode::CONFLICT, detail_body(&code, "a sessão antiga não fechou", json!({}))),
        Ok(Err(code)) => answer(&headers, StatusCode::UNPROCESSABLE_ENTITY, detail_body(&code, "a sessão não reabriu", json!({}))),
        Err(error) => {
            tracing::error!(code = "restore_open_failed", error = &error as &dyn std::error::Error, session = %name, "a reabertura da sessão caída parou no meio");
            answer(&headers, StatusCode::INTERNAL_SERVER_ERROR, detail_body("restore_open_failed", "a sessão não reabriu", json!({})))
        }
    }
}

/// O continue do "Reabrir e continuar": só pelo clique, com o texto do reboot (o turno pode ter sido cortado no
/// meio de um comando). Os tetos do registro valem; a chave é a queda, então a mesma queda continua uma vez.
pub(crate) async fn continue_after_reopen(resume: &dyn Resume, ledger: &std::sync::Mutex<Ledger>, name: &str, fallen: &Fallen) -> Result<(), String> {
    let key = format!("fallen:{}:{}", fallen.key, fallen.died_at);
    let lock = || ledger.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let allowed = lock().allow(name, Source::OomButton, &key, StopKind::Other, resume.now());
    if let Err(cap) = allowed {
        let code = format!("auto_continue_capped:{}", cap.code());
        resume.diary(name, &code, "reabrir e continuar: um teto do registro barrou");
        return Err(code);
    }
    match resume.send(name, hangar_auto_continue::text::REBOOT).await {
        Ok(()) => {
            lock().record(name, Source::OomButton, &key, StopKind::Other, resume.now());
            resume.diary(name, "auto_continue_sent", "reabrir e continuar: o turno cortado seguiu");
            Ok(())
        }
        Err(code) => {
            resume.diary(name, &format!("auto_continue_failed:{code}"), "reabrir e continuar: o envio do continue foi recusado");
            Err(code)
        }
    }
}

/// Nomes reabrindo agora; sai quando a tarefa da reabertura acaba, mesmo com o cliente já desconectado.
static REOPENING: std::sync::Mutex<std::collections::BTreeSet<String>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

pub(crate) struct Reopening(String);

impl Reopening {
    pub(crate) fn begin(name: &str) -> Option<Self> {
        REOPENING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(name.to_owned()).then(|| Self(name.to_owned()))
    }
    #[cfg(test)]
    fn active(name: &str) -> bool { REOPENING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(name) }
}

impl Drop for Reopening {
    fn drop(&mut self) { REOPENING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&self.0); }
}

/// `POST /api/sessions/{name}/dismiss`: tira a caída da lista sem tocar em sessão nenhuma. Só age se o nome
/// ainda está caído: a linha velha no app não fecha a sessão que acabou de reabrir com o mesmo nome.
pub async fn dismiss_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    let guest = crate::login_guests::gate::login(&req).map(|login| login.guest.clone());
    let owner = match crate::routes::gate(&st, peer, &req).await { Ok((_, owner)) => owner, Err(e) => return crate::auth::unavailable(e) };
    let own = !owner && match session_name(req.uri().path()) { Some(name) => crate::login_guests::gate::owns(&st, guest.as_ref(), &name).await, None => false };
    if !owner && !own { return answer(&headers, StatusCode::FORBIDDEN, detail_body("erro_so_dono", "só o dono dispensa a sessão", json!({}))); }
    let (Some(name), Some(dirs)) = (session_name(req.uri().path()), st.list.env().dirs.clone()) else {
        return answer(&headers, StatusCode::NOT_FOUND, detail_body("session_not_fallen", "a sessão não está caída", json!({})));
    };
    // Reabrindo (por outro aparelho): dispensar agora tiraria o registro, e a reabertura que falhar não teria
    // mais como tentar de novo pela lista. A marca vem antes da leitura: a reabertura que terminar entre as
    // duas já tirou o registro, e o `forget` não apaga da fotografia a sessão que acabou de voltar.
    let Some(_hold) = Reopening::begin(&name) else {
        return answer(&headers, StatusCode::CONFLICT, detail_body("session_reopening", "a sessão está reabrindo", json!({"name": name})));
    };
    let Some(fallen) = get(&dirs.home, &name) else {
        return answer(&headers, StatusCode::NOT_FOUND, detail_body("session_not_fallen", "a sessão não está caída", json!({"name": name})));
    };
    // O órfão de pé voltaria na próxima busca e seguiria segurando o nome.
    let lifecycle = crate::auth::query_param(req.uri().query(), "lifecycle_id");
    if !super::orphans::accepts_action(&fallen, lifecycle.as_deref()) {
        let (code, message) = if lifecycle.is_none() {
            ("fallen_lifecycle_missing", "atualize o app para agir nesta sessão caída")
        } else {
            ("fallen_session_changed", "a linha da sessão mudou; atualize a lista")
        };
        return answer(&headers, StatusCode::CONFLICT, detail_body(code, message, json!({})));
    }
    if fallen.cause == super::orphans::CAUSE {
        let task = tokio::spawn(async move {
            let _hold = _hold;
            let _claim = super::open::NameClaim::take(&dirs.home, &name).map_err(|_| "erro_nome_em_uso")?;
            super::orphans::end(&dirs.home, &name, &fallen).await?;
            super::restore::forget(&dirs.home, &name);
            Ok::<(), &'static str>(())
        });
        match task.await {
            Ok(Ok(())) => return answer(&headers, StatusCode::OK, json!({"ok": true})),
            Ok(Err(code)) => return answer(&headers, StatusCode::CONFLICT, detail_body(code, "a sessão antiga não fechou", json!({}))),
            Err(error) => {
                tracing::error!(code = "psmux_orphan_dismiss_failed", error = &error as &dyn std::error::Error, "a dispensa da sessão caída parou no meio");
                return answer(&headers, StatusCode::INTERNAL_SERVER_ERROR, detail_body("psmux_orphan_dismiss_failed", "a sessão não foi dispensada", json!({})));
            }
        }
    }
    super::restore::forget(&dirs.home, &name);
    answer(&headers, StatusCode::OK, json!({"ok": true}))
}

/// O `<r>` da última linha `Failed with result '<r>'` do journal da unidade.
pub fn failure(journal: &str) -> Option<String> {
    journal.lines().rev().find_map(|line| {
        let rest = line.split("Failed with result '").nth(1)?;
        Some(rest.split('\'').next()?.to_owned()).filter(|r| !r.is_empty())
    })
}

/// A unidade do systemd de um processo: o último trecho do cgroup v2 quando é um escopo.
pub fn unit_of_cgroup(cgroup: &str) -> Option<String> {
    let path = cgroup.lines().find_map(|line| line.strip_prefix("0::"))?;
    let unit = path.trim().rsplit('/').next()?;
    // Só o escopo que o tmux abre por pane é da sessão; sem ele o pane herda o grupo do servidor ou do login.
    (unit.starts_with("tmux-spawn-") && unit.ends_with(".scope")).then(|| unit.to_owned())
}

/// A unidade do pane de cada sessão (o processo que o multiplexador lançou), numa consulta só. Relida a
/// cada tique: o pane recriado com o mesmo nome (troca de conta, `/recarregar`) tem outra unidade. Só Linux.
pub async fn pane_units(program: &std::ffi::OsStr) -> BTreeMap<String, String> {
    if !cfg!(target_os = "linux") { return BTreeMap::new(); }
    crate::accounts::release::panes(program).await.into_iter().filter_map(|(pid, name)| {
        Some((name, unit_of_cgroup(&std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?)?))
    }).collect()
}

async fn journal(unit: &str) -> Option<String> {
    let run = tokio::process::Command::new("journalctl")
        // `-b`: o nome do escopo pode se repetir entre boots, e a falha de um boot antigo não é desta sessão.
        .args(["--user", "-b", "-u", unit, "-o", "cat", "-n", "20", "--no-pager"])
        .stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).kill_on_drop(true).output();
    match tokio::time::timeout(Duration::from_secs(2), run).await {
        Ok(Ok(out)) => Some(String::from_utf8_lossy(&out.stdout).into_owned()),
        Ok(Err(error)) => { tracing::warn!(code = "fallen_journal_failed", error = &error as &dyn std::error::Error, %unit, "journalctl não rodou"); None }
        Err(_) => { tracing::warn!(code = "fallen_journal_timeout", %unit, "journalctl passou de 2 s"); None }
    }
}

/// O systemd grava o `Failed with result` alguns segundos depois de matar o escopo.
const JOURNAL_TRIES: u32 = 4;
const JOURNAL_GAP: Duration = Duration::from_secs(5);

/// A falha do escopo `unit`, esperando o journal alcançar a morte; sem ela, `OTHER`. O `Consumed …` sai por
/// último: com ele e sem `Failed`, não há o que esperar.
pub async fn cause(unit: &str) -> String {
    for attempt in 0..JOURNAL_TRIES {
        let text = journal(unit).await.unwrap_or_default();
        if let Some(found) = failure(&text) { return found; }
        if text.contains(": Consumed ") { return OTHER.to_owned(); }
        if attempt + 1 < JOURNAL_TRIES { tokio::time::sleep(JOURNAL_GAP).await; }
    }
    tracing::warn!(code = "fallen_journal_silent", %unit, "o journal não disse como a unidade acabou; a sessão fica na lista como terminal_died");
    OTHER.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::fallen_store::oom;

    #[test]
    fn the_oomd_kill_of_november_6_is_a_failure_and_a_normal_end_is_not() {
        let oomd = "Started tmux child pane 1674300 launched by process 1637.\n\
            tmux-spawn-c2949ae0-48a7-4308-bbe6-74c96151cf1c.scope: systemd-oomd killed 118 process(es) in this unit.\n\
            tmux-spawn-c2949ae0-48a7-4308-bbe6-74c96151cf1c.scope: Failed with result 'oom-kill'.\n\
            tmux-spawn-c2949ae0-48a7-4308-bbe6-74c96151cf1c.scope: Consumed 3h 40.261s CPU time over 13h 25min 51.639s wall clock time, 5.6G memory peak, 10.9G memory swap peak.";
        assert_eq!(failure(oomd).as_deref(), Some("oom-kill"));
        let exit = "Started tmux child pane 1976563 launched by process 1637.\n\
            tmux-spawn-becb7e48-f1bb-4aa5-9a55-9eb6cf7deed2.scope: Consumed 1min 17.447s CPU time over 7min 16.148s wall clock time, 937.3M memory peak, 51.3M memory swap peak.";
        assert_eq!(failure(exit), None, "/exit: a pessoa saiu");
        let killed = "teste.scope: Killed unit cgroup '/user.slice/x/teste.scope' with SIGKILL on client request.";
        assert_eq!(failure(killed), None);
    }

    #[test]
    fn the_unit_is_the_scope_of_the_cgroup() {
        let cgroup = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/tmux-spawn-7ba9eb0b-4cd5-4c65-a55e-68d979c03ed7.scope\n";
        assert_eq!(unit_of_cgroup(cgroup).as_deref(), Some("tmux-spawn-7ba9eb0b-4cd5-4c65-a55e-68d979c03ed7.scope"));
        assert_eq!(unit_of_cgroup("0::/user.slice/user-1000.slice/session-2.slice\n"), None);
        // Tmux sem escopo por pane: o login e o terminal se repetem entre sessões e boots, não dizem qual caiu.
        assert_eq!(unit_of_cgroup("0::/user.slice/user-1000.slice/session-2.scope\n"), None);
        assert_eq!(unit_of_cgroup("0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-kitty-1234.scope\n"), None);
    }

    /// Um nome reabre uma vez por vez, e fica livre quando a reabertura acaba (o fim da tarefa solta a marca).
    #[test]
    fn a_name_reopens_once_at_a_time() {
        let first = Reopening::begin("reabre-um").expect("primeira reabertura");
        assert!(Reopening::begin("reabre-um").is_none(), "a segunda espera");
        assert!(Reopening::active("reabre-um"));
        drop(first);
        assert!(!Reopening::active("reabre-um"));
        assert!(Reopening::begin("reabre-um").is_some());
    }

    #[derive(Default)]
    struct FakeResume { sent: std::sync::Mutex<Vec<(String, String)>>, diary: std::sync::Mutex<Vec<String>>, refuse: bool }

    impl Resume for FakeResume {
        fn send<'a>(&'a self, name: &'a str, text: &'a str) -> futures_util::future::BoxFuture<'a, Result<(), String>> {
            self.sent.lock().unwrap().push((name.to_owned(), text.to_owned()));
            let refuse = self.refuse;
            Box::pin(async move { if refuse { Err("erro_envio_falhou".to_owned()) } else { Ok(()) } })
        }
        fn note<'a>(&'a self, _name: &'a str, _id: &'a str, _call: &'a str, _text: String, _meta: Value) -> futures_util::future::BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
        fn diary(&self, _name: &str, code: &str, _reason: &'static str) { self.diary.lock().unwrap().push(code.to_owned()); }
        fn now(&self) -> f64 { 2_000_000.0 }
        fn hhmm(&self, _at: f64) -> String { String::new() }
    }

    /// "Reabrir e continuar": a mesma queda continua uma vez, também depois de reiniciar o servidor; outra queda
    /// (inclusive a que não foi falta de memória) continua; o envio recusado não gasta a vez.
    #[tokio::test]
    async fn reopen_with_continue_sends_once() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = std::sync::Mutex::new(Ledger::load(hangar_auto_continue::ledger::path(dir.path())));
        let fake = FakeResume::default();
        let fall = oom("k1");
        assert_eq!(continue_after_reopen(&fake, &ledger, "s1", &fall).await, Ok(()));
        assert_eq!(continue_after_reopen(&fake, &ledger, "s1", &fall).await, Err("auto_continue_capped:once".to_owned()), "o mesmo clique de novo");
        let reloaded = std::sync::Mutex::new(Ledger::load(hangar_auto_continue::ledger::path(dir.path())));
        assert_eq!(continue_after_reopen(&fake, &reloaded, "s1", &fall).await, Err("auto_continue_capped:once".to_owned()),
            "o registro em disco vale depois de reiniciar");
        let other = Fallen { died_at: 20.0, cause: "signal".into(), ..oom("k1") };
        assert_eq!(other.problem(), OTHER);
        assert_eq!(continue_after_reopen(&fake, &reloaded, "s1", &other).await, Ok(()), "outra queda; terminal_died também aceita");
        assert_eq!(*fake.sent.lock().unwrap(), [("s1".to_owned(), hangar_auto_continue::text::REBOOT.to_owned()),
            ("s1".to_owned(), hangar_auto_continue::text::REBOOT.to_owned())]);
        assert_eq!(*fake.diary.lock().unwrap(), ["auto_continue_sent", "auto_continue_capped:once", "auto_continue_capped:once", "auto_continue_sent"]);

        let dir = tempfile::tempdir().unwrap();
        let ledger = std::sync::Mutex::new(Ledger::load(hangar_auto_continue::ledger::path(dir.path())));
        let refused = FakeResume { refuse: true, ..FakeResume::default() };
        assert_eq!(continue_after_reopen(&refused, &ledger, "s1", &fall).await, Err("erro_envio_falhou".to_owned()));
        assert_eq!(*refused.diary.lock().unwrap(), ["auto_continue_failed:erro_envio_falhou"]);
        assert_eq!(continue_after_reopen(&fake, &ledger, "s1", &fall).await, Ok(()), "o envio recusado não gastou a vez");
    }

}
