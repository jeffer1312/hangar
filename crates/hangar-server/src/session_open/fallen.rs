//! Sessões com terminal que saíram do multiplexador sem o fechamento pelo Hangar (`forget`): o `systemd-oomd`
//! que mata o escopo do pane, o pane derrubado junto com o servidor, qualquer morte do agente. Todas viram
//! registro: só deixa de ser reabrível a sessão que o Hangar fechou ou que a pessoa encerrou no próprio agente
//! (`/exit`, que o plugin do Claude avisa no `session.end` com `USER_EXIT`). A causa vem do journal da
//! unidade do pane (`Failed with result`) quando há; sem ela, `terminal_died`.
//!
//! O registro é pelo nome, em memória atrás de `MAP` e espelhado em `~/.hangar/fallen-sessions.json`. A lista
//! mostra cada um como linha `dead`; o Reabrir volta pelo spec (`restore::reopen`) e o `DELETE` o dispensa.
use std::collections::{BTreeMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use hangar_api::session::SessionRow;
use hangar_auto_continue::{Ledger, Source, StopKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::AgentProvider;
use super::restore::{Entry, LiveResume, Resume};
use crate::routes::{AppState, cors};
use crate::session_write::{detail_body, json_response, session_name};

pub const FILE: &str = "fallen-sessions.json";
pub const OOM: &str = "terminal_out_of_memory";
pub const OTHER: &str = "terminal_died";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fallen {
    /// A chave do spec (`session-specs/<key>.json`).
    pub key: String,
    pub provider: AgentProvider,
    pub conversation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    /// A pasta do spec, para a linha da lista.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    pub died_at: f64,
    /// O `<r>` de `Failed with result '<r>'` (`oom-kill`, …), `psmux_orphan`, ou `terminal_died` sem a linha.
    pub cause: String,
    /// O servidor do psmux que perdeu a ficha e segue de pé: Reabrir e Dispensar o encerram antes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orphan_pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orphan_birth: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orphan_descendants: Vec<(u32, u64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orphan_transcript: Option<String>,
    /// O convidado com login dono da sessão quando ela caiu (`restore::Entry::guest`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guest: Option<String>,
}

impl Fallen {
    /// O problema da linha na lista.
    pub fn problem(&self) -> &'static str { if self.cause == "oom-kill" { OOM } else { OTHER } }

    /// A entrada da fotografia com que o restore a reabre.
    pub fn entry(&self, name: &str) -> Entry {
        Entry { name: name.to_owned(), provider: self.provider, conversation: self.conversation.clone(),
            transcript: self.orphan_transcript.clone(), permission_mode: self.permission_mode.clone(), missing_since: None, unit: None,
            turn_open: false, last_line: None, guest: self.guest.clone() }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Stored { version: u32, sessions: BTreeMap<String, Fallen> }

/// O mapa e a pasta de onde veio: outra pasta (os testes) relê do disco.
static MAP: std::sync::Mutex<Option<(PathBuf, BTreeMap<String, Fallen>)>> = std::sync::Mutex::new(None);

fn path(home: &Path) -> PathBuf { home.join(".hangar").join(FILE) }

/// Ausente = vazio; ilegível também, com aviso.
fn load(home: &Path) -> BTreeMap<String, Fallen> {
    match std::fs::read(path(home)) {
        Ok(raw) => serde_json::from_slice::<Stored>(&raw).map(|s| s.sessions).unwrap_or_else(|error| {
            tracing::warn!(code = "fallen_unreadable", error = &error as &dyn std::error::Error, "registro das sessões caídas ilegível; começa vazio");
            BTreeMap::new()
        }),
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(code = "fallen_unreadable", kind = ?error.kind(), "registro das sessões caídas ilegível");
            }
            BTreeMap::new()
        }
    }
}

/// Aplica `change` sob a trava; `true` dele grava o arquivo, ainda sob a trava.
fn with<T>(home: &Path, change: impl FnOnce(&mut BTreeMap<String, Fallen>) -> (T, bool)) -> T {
    with_persisted(home, change).0
}

fn with_persisted<T>(home: &Path, change: impl FnOnce(&mut BTreeMap<String, Fallen>) -> (T, bool)) -> (T, bool) {
    let mut guard = MAP.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if guard.as_ref().is_some_and(|(from, _)| from != home) { *guard = None; }
    let (_, map) = guard.get_or_insert_with(|| (home.to_owned(), load(home)));
    let (out, changed) = change(map);
    if changed {
        let stored = Stored { version: 1, sessions: map.clone() };
        let written = std::fs::create_dir_all(home.join(".hangar"))
            .and_then(|()| crate::runtime::queue::atomic_write(&path(home), &serde_json::to_vec_pretty(&stored)?));
        if let Err(error) = written {
            tracing::warn!(code = "fallen_unwritten", kind = ?error.kind(), "registro das sessões caídas não gravado; vale até o restart");
            return (out, false);
        }
    }
    (out, true)
}

/// O motivo do `session.end` do Claude quando a pessoa sai pelo próprio agente (`/exit`, Ctrl+D). O pane
/// derrubado (SIGHUP, SIGTERM) chega como `other`.
pub const USER_EXIT: &str = "prompt_input_exit";

/// Quando cada nome avisou a saída pela pessoa. À parte do estado do plugin (`plugin::Store`), que a morte da
/// sessão apaga antes de o laço do restore ver a sumida.
static LEFT: std::sync::Mutex<BTreeMap<String, (std::time::Instant, String)>> = std::sync::Mutex::new(BTreeMap::new());

/// Cada estado que o plugin manda: `fim` com `USER_EXIT` marca a saída daquela vida (a chave da sessão); qualquer
/// outro a desfaz.
pub fn note_state(name: &str, key: &str, state: &str, reason: Option<&str>) {
    let mut left = LEFT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    left.retain(|_, (at, _)| at.elapsed() < LEFT_FOR);
    if state == "fim" && reason == Some(USER_EXIT) { left.insert(name.to_owned(), (std::time::Instant::now(), key.to_owned())); } else { left.remove(name); }
}

/// A sessão sumida foi encerrada pela pessoa: a marca é do Claude, de perto da saída e da mesma vida. A chave
/// atravessa o `/clear` e o `/resume`, que trocam a conversa; a sessão nova com o nome nasce com outra.
pub fn left_by_user(name: &str, provider: AgentProvider, key: &str) -> bool {
    provider == AgentProvider::Claude && LEFT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(name)
        .is_some_and(|(at, left)| at.elapsed() < LEFT_FOR && left == key)
}

const LEFT_FOR: Duration = Duration::from_secs(300);

pub fn get(home: &Path, name: &str) -> Option<Fallen> { with(home, |map| (map.get(name).cloned(), false)) }

#[cfg(windows)]
pub(super) fn remember_orphan_descendants(home: &Path, name: &str, expected: &Fallen, descendants: &[(u32, u64)]) -> bool {
    let (matched, saved) = with_persisted(home, |map| {
        let Some(row) = map.get_mut(name).filter(|row| *row == expected) else { return (false, false); };
        row.orphan_descendants = descendants.to_vec();
        (true, true)
    });
    matched && saved
}

#[cfg(test)]
fn insert(home: &Path, name: &str, fallen: Fallen) {
    with(home, |map| ((), map.insert(name.to_owned(), fallen.clone()).as_ref() != Some(&fallen)));
}

/// Grava só se o nome não foi fechado de propósito desde `since`. Conferido sob a trava do mapa: o `forget`
/// marca antes de remover, então ou ele vê o registro e o tira, ou a gravação vê a marca e desiste.
pub fn insert_unless_forgotten(home: &Path, name: &str, since: std::time::Instant, fallen: Fallen) -> bool {
    let cause = fallen.problem();
    let (inserted, new) = with(home, |map| {
        if forgotten_since(name, since) { return ((false, false), false); }
        // O órfão do psmux guarda o pid que o Reabrir e o Dispensar encerram: a morte comum do pane não o troca.
        if fallen.cause != super::orphans::CAUSE && map.get(name).is_some_and(|old| old.cause == super::orphans::CAUSE) {
            return ((false, false), false);
        }
        let changed = map.insert(name.to_owned(), fallen.clone()).as_ref() != Some(&fallen);
        ((true, changed), changed)
    });
    // Só a queda nova: a mesma relida não conta de novo.
    if new && let Some(telemetry) = crate::telemetry_hooks::installed() {
        use hangar_telemetry::events::{Code, Dims, Event};
        telemetry.count(Event::SessionFallen, Dims::new().with("cause", Code::fixed(cause)), 1);
        // O contador não sai do aparelho; o registro leva a hora e o retrato da máquina (memória, swap, carga).
        if let Some(health) = health_cause(&fallen.cause) {
            crate::telemetry_hooks::report_health("terminal_fallen", health, hangar_usage_diary::Severity::Error, None,
                vec![("provider", fallen.provider.name().to_owned()), ("surface", "terminal".to_owned())], None);
        }
    }
    inserted
}

/// O relatório de erro só sai com a queda que o journal provou: sem a linha, a sumida pode ser a saída normal de
/// um agente que não avisa (o `/quit` do Codex).
fn health_cause(cause: &str) -> Option<&'static str> {
    match cause { "oom-kill" => Some("out_of_memory"), OTHER => None, _ => Some("died") }
}

pub(crate) fn remember_provider_switch(home: &Path, name: &str, fallen: Fallen) -> bool {
    with_persisted(home, |map| {
        map.insert(name.to_owned(), fallen);
        ((), true)
    }).1
}

pub fn remove(home: &Path, name: &str) -> Option<Fallen> {
    with(home, |map| { let gone = map.remove(name); let changed = gone.is_some(); (gone, changed) })
}

/// Nome com sessão viva (com ou sem terminal) não está caído: a sessão voltou por outro caminho.
pub fn forget_live(home: &Path, live: &HashSet<String>) {
    with(home, |map| { let before = map.len(); map.retain(|name, _| !live.contains(name)); ((), map.len() != before) });
}

/// As caídas sem sessão viva com o nome, como linhas `dead` da lista que o dono vê. Só na publicação: a foto
/// da lista (`Produced`) segue só com as vivas, que é o que push, grupos e as rotas leem. O registro na
/// memória é o que o laço do restore carregou na subida.
pub fn rows(home: &Path, live: &[&SessionRow]) -> Vec<SessionRow> {
    let names: HashSet<&str> = live.iter().map(|r| r.name.as_str()).collect();
    with(home, |map| (map.iter().filter(|(name, _)| !names.contains(name.as_str())).filter_map(|(name, fallen)| {
        let lifecycle = super::orphans::lifecycle(fallen);
        if fallen.cause == super::orphans::CAUSE && lifecycle.is_none() { return None; }
        let row = json!({"name": name, "provider": fallen.provider.name(), "state": "dead", "problema": fallen.problem(),
            "cwd": fallen.cwd, "last_activity": fallen.died_at, "lifecycle_id": lifecycle});
        serde_json::from_value::<SessionRow>(row)
            .inspect_err(|error| tracing::warn!(code = "fallen_row_invalid", %error, session = %name, "linha da sessão caída não montada"))
            .ok()
    }).collect(), false))
}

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

/// Quando cada nome foi fechado de propósito pela última vez: a confirmação que começou antes disso não
/// grava (o nome pode ter sido aberto e fechado de novo enquanto o journal era lido).
static FORGOTTEN: std::sync::Mutex<BTreeMap<String, std::time::Instant>> = std::sync::Mutex::new(BTreeMap::new());

pub fn mark_forgotten(name: &str) {
    let now = std::time::Instant::now();
    let mut forgotten = FORGOTTEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // A confirmação em voo dura no máximo o journal (~20 s): marca mais velha que isso não decide mais nada.
    forgotten.retain(|_, at| now.duration_since(*at) < Duration::from_secs(120));
    forgotten.insert(name.to_owned(), now);
}

fn forgotten_since(name: &str, since: std::time::Instant) -> bool {
    FORGOTTEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(name).is_some_and(|at| *at >= since)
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

    fn oom(key: &str) -> Fallen {
        Fallen { key: key.into(), provider: AgentProvider::Claude, conversation: Some("c1".into()), permission_mode: None,
            cwd: Some("/home/x".into()), died_at: 10.0, cause: "oom-kill".into(), orphan_pid: None, orphan_birth: None, orphan_descendants: Vec::new(), orphan_transcript: None, guest: None }
    }

    fn row(name: &str) -> SessionRow { serde_json::from_value(json!({"name": name, "provider": "claude", "state": "idle"})).unwrap() }

    /// A caída vira linha `dead` com o problema e a pasta; com sessão viva do mesmo nome, nenhuma linha.
    #[test]
    fn a_fallen_session_is_a_dead_row_until_a_live_one_takes_the_name() {
        let home = tempfile::tempdir().unwrap();
        insert(home.path(), "connect", oom("k1"));
        let other = row("outra");
        let dead = rows(home.path(), &[&other]);
        assert_eq!(dead.iter().map(|r| (r.name.as_str(), r.state.as_str(), r.problema.as_deref(), r.cwd.as_deref())).collect::<Vec<_>>(),
            vec![("connect", "dead", Some(OOM), Some("/home/x"))]);
        assert!(rows(home.path(), &[&row("connect")]).is_empty(), "a viva com o nome esconde a caída");
    }

    /// O registro sobrevive ao restart (arquivo) e sai quando a sessão volta viva ou é dispensada.
    #[test]
    fn the_record_survives_a_restart_and_leaves_when_the_name_lives_again() {
        let home = tempfile::tempdir().unwrap();
        insert(home.path(), "a", oom("k1"));
        insert(home.path(), "b", oom("k2"));
        *MAP.lock().unwrap() = None;
        assert_eq!(get(home.path(), "a"), Some(oom("k1")), "relido do arquivo");
        forget_live(home.path(), &HashSet::from(["a".to_owned()]));
        assert_eq!(get(home.path(), "a"), None);
        assert_eq!(remove(home.path(), "b"), Some(oom("k2")));
        *MAP.lock().unwrap() = None;
        assert_eq!(get(home.path(), "b"), None, "relido do arquivo, sem a dispensada");
    }

    /// Dispensada (ou reaberta e fechada) enquanto o journal era lido: a confirmação que começou antes não grava.
    #[test]
    fn a_name_closed_after_the_check_started_is_not_recorded() {
        let home = tempfile::tempdir().unwrap();
        let started = std::time::Instant::now();
        assert!(insert_unless_forgotten(home.path(), "antes", started, oom("k1")));
        mark_forgotten("depois");
        assert!(!insert_unless_forgotten(home.path(), "depois", started, oom("k2")));
        assert_eq!(get(home.path(), "depois"), None);
        assert_eq!(get(home.path(), "antes"), Some(oom("k1")));
    }

    /// Só a queda que o journal provou vai como erro de saúde: a sumida sem a linha pode ser o `/quit` do Codex.
    #[test]
    fn only_a_fall_the_journal_proved_is_reported_as_an_error() {
        assert_eq!(health_cause("oom-kill"), Some("out_of_memory"));
        assert_eq!(health_cause("signal"), Some("died"));
        assert_eq!(health_cause(OTHER), None);
    }

    /// A morte do pane não troca o registro do servidor do psmux órfão: sem o pid dele o Reabrir não o encerra.
    #[tokio::test(start_paused = true)]
    async fn a_plain_death_does_not_replace_a_psmux_orphan() {
        let home = tempfile::tempdir().unwrap();
        let orphan = Fallen { cause: super::super::orphans::CAUSE.into(), orphan_pid: Some(7), ..oom("k1") };
        let started = tokio::time::Instant::now().into_std();
        assert!(insert_unless_forgotten(home.path(), "orfa", started, orphan.clone()));
        insert_unless_forgotten(home.path(), "orfa", started, Fallen { cause: OTHER.into(), ..oom("k1") });
        assert_eq!(get(home.path(), "orfa"), Some(orphan));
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

    #[test]
    fn the_problem_tells_memory_from_any_other_failure() {
        let fallen = |cause: &str| Fallen { key: "k".into(), provider: AgentProvider::Claude, conversation: None,
            permission_mode: None, cwd: None, died_at: 0.0, cause: cause.into(), orphan_pid: None, orphan_birth: None, orphan_descendants: Vec::new(), orphan_transcript: None, guest: None };
        assert_eq!(fallen("oom-kill").problem(), OOM);
        assert_eq!(fallen("signal").problem(), OTHER);
    }
}
