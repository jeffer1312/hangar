//! Duas e três máquinas de verdade, cada uma com a própria pasta pessoal e a própria porta: o que se muda numa vale nas outras.
use std::{collections::BTreeSet, net::SocketAddr, path::{Path, PathBuf}, sync::{Arc, atomic::{AtomicBool, Ordering}}, time::Duration};

use base64::Engine as _;
use hangar_server::{
    accounts::{AccountService, environment::AccountEnvironment},
    groups::peers::{PeerBook, PeerClient},
    main_machine::{MainMachine, cycle::{relay, spawn, sync}},
    routes::AppState,
};
use reqwest::Method;
use serde_json::{Value, json};
use tokio::task::JoinHandle;

const RULE: &str = "claude_instructions/rules/a.md";
const SKILL: &str = "claude_skills/skills/x";
#[cfg(unix)]
const HOOK: &str = "claude_hooks/hooks:Stop";
const AUTO_HIDE: &str = "hangar_settings/auto_hide";
const SYNC: &str = "/api/main-machine/differences/sync";
const COPY: &str = "/api/main-machine/differences/copy";
const SEND: &str = "/api/main-machine/differences/send";
const GIT_LOGIN: &str = "/api/main-machine/git-login";
const IGNORE: &str = "/api/main-machine/differences/ignore";
const UNDO: &str = "/api/main-machine/undo";
const BATCH: &str = "l1";
const BACKUPS: &str = ".hangar/config-sync/backups";
/// Bem menos que a volta do ciclo (60 s): o que chega antes dela chegou pelo aviso.
const LIMIT: Duration = Duration::from_secs(20);

struct Running(JoinHandle<()>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Machine {
    home: tempfile::TempDir,
    st: Arc<AppState>,
    address: SocketAddr,
    _server: Running,
}

impl Machine {
    async fn new(id: &str) -> Self {
        Self::with(id, MainMachine::default()).await
    }

    async fn with(id: &str, main_machine: MainMachine) -> Self {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".hangar/config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::create_dir_all(home.path().join(".claude/rules")).unwrap();
        std::fs::write(config.join(".env"), format!("CP_SERVER_ID={id}\n")).unwrap();
        std::fs::write(config.join("peers.json"), "{}").unwrap();
        // Sem o nome do programa do Hangar, os hooks que ele instala depois de aplicar passariam por hooks da pessoa.
        #[cfg(unix)]
        {
            let bin = home.path().join(".hangar/bin");
            std::fs::create_dir_all(&bin).unwrap();
            for name in ["hangar-launcher", "hangar-hooks"] {
                std::os::unix::fs::symlink(std::env::current_exe().unwrap(), bin.join(name)).unwrap();
            }
        }
        Self::up(id, home, main_machine).await
    }

    /// O servidor cai e sobe de novo na mesma pasta: só fica o que está no disco. A porta é outra.
    async fn restarted(self, id: &str) -> Self {
        let Self { home, _server, .. } = self;
        drop(_server);
        Self::up(id, home, MainMachine::default()).await
    }

    async fn up(id: &str, home: tempfile::TempDir, main_machine: MainMachine) -> Self {
        let config = home.path().join(".hangar/config");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let mut st = crate::common::test_state(address, "fixture-internal", "fixture-owner");
        st.accounts = AccountService::new(AccountEnvironment::for_home(home.path()));
        st.hangar_dir = home.path().join(".hangar");
        st.origins_home = home.path().to_path_buf();
        st.peers = Arc::new(PeerClient::new(PeerBook::new(Some(config.join("peers.json")))));
        st.set_server_id(id.into());
        st.main_machine = Arc::new(main_machine);
        let st = Arc::new(st);
        let router = hangar_server::routes::router(st.clone());
        let server = tokio::spawn(async move {
            axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
        });
        Self { home, st, address, _server: Running(server) }
    }

    fn knows(&self, others: &[(&str, SocketAddr)]) {
        let peers: serde_json::Map<String, Value> = others
            .iter()
            .map(|(id, address)| ((*id).to_owned(), json!({"base_url": format!("http://{address}"), "token": "fixture-owner"})))
            .collect();
        std::fs::write(self.path(".hangar/config/peers.json"), Value::Object(peers).to_string()).unwrap();
    }

    fn path(&self, path: &str) -> PathBuf {
        self.home.path().join(path)
    }

    fn edit(&self, text: &str) {
        std::fs::write(self.path(".claude/rules/a.md"), text).unwrap();
    }

    fn text(&self) -> Option<String> {
        std::fs::read_to_string(self.path(".claude/rules/a.md")).ok()
    }

    fn prefer(&self, values: Value) {
        std::fs::write(self.path(".claude/runtime-config.json"), values.to_string()).unwrap();
    }

    fn auto_hide(&self, value: Value) {
        std::fs::write(self.path(".hangar/session-auto-hide.json"), value.to_string()).unwrap();
    }

    fn hiding(&self) -> Option<Value> {
        let raw = std::fs::read(self.path(".hangar/session-auto-hide.json")).ok()?;
        Some(serde_json::from_slice(&raw).unwrap())
    }

    fn preferences(&self) -> Value {
        serde_json::from_slice(&std::fs::read(self.path(".claude/runtime-config.json")).unwrap()).unwrap()
    }

    /// Grava a skill `x` sem esperar a hora de conferir o que só vai com o toque.
    fn teach(&self, text: &str) {
        std::fs::create_dir_all(self.path(".claude/skills/x")).unwrap();
        std::fs::write(self.path(".claude/skills/x/SKILL.md"), text).unwrap();
        self.st.main_machine.remeasure();
    }

    fn skill(&self) -> Option<String> {
        std::fs::read_to_string(self.path(".claude/skills/x/SKILL.md")).ok()
    }

    /// Um hook que roda o arquivo da skill `x` desta máquina.
    #[cfg(unix)]
    fn hook(&self) {
        let command = self.path(".claude/skills/x/SKILL.md").display().to_string();
        let hooks = json!({"Stop": [{"hooks": [{"type": "command", "command": command}]}]});
        std::fs::write(self.path(".claude/settings.json"), json!({"hooks": hooks}).to_string()).unwrap();
        self.st.main_machine.remeasure();
    }

    #[cfg(unix)]
    fn hooked(&self) -> bool {
        std::fs::read_to_string(self.path(".claude/settings.json")).is_ok_and(|text| text.contains("skills/x/SKILL.md"))
    }

    /// Toca em "Sincronizar" e vai até o fim, com as rodadas que o ciclo faria. Devolve a linha do andamento.
    async fn tap(&self, entry: &str, keep: &str) -> Value {
        self.tap_all(&[(entry, keep)]).await.remove(0)
    }

    /// Só o toque, sem esperar o fim.
    #[cfg(unix)]
    async fn send_all(&self, picks: &[(&str, &str)]) -> Value {
        self.send(SYNC, None, picks).await
    }

    async fn send(&self, path: &str, batch: Option<&str>, picks: &[(&str, &str)]) -> Value {
        let view = self.view().await;
        // Num lote, as versões que a tela mostrou dos dois lados vão junto.
        let entries: Vec<Value> = picks.iter().map(|(entry, keep)| match batch.and_then(|_| difference(&view, entry)) {
            Some(shown) if path != COPY => json!({"entry": entry, "keep": keep, "version": shown["version"], "main_version": shown["main_version"]}),
            _ => json!({"entry": entry, "keep": keep}),
        }).collect();
        let mut body = json!({"entries": entries});
        if let Some(batch) = batch {
            body["batch"] = json!(batch);
        }
        let (status, reply) = self.ask(Method::POST, path, Some(body)).await;
        assert_eq!(status, 200, "{reply}");
        reply
    }

    #[cfg(unix)]
    async fn progress(&self, entry: &str) -> Value {
        let view = self.view().await;
        view["syncs"].as_array().unwrap().iter().find(|row| row["entry"] == entry).unwrap()["state"].clone()
    }

    /// Copia a versão daqui só para quem não tem a entrada, e espera o fim.
    async fn copy_missing(&self, entry: &str) -> Value {
        let mut changes = self.st.main_machine.changes();
        let body = json!({"entries": [{"entry": entry, "keep": "here"}]});
        assert_eq!(self.ask(Method::POST, COPY, Some(body)).await.0, 200);
        let finished = async {
            loop {
                changes.borrow_and_update();
                let view = self.view().await;
                let row = view["syncs"].as_array().unwrap().iter().find(|row| row["entry"] == entry).unwrap();
                if row["state"] != "sending" {
                    return row.clone();
                }
                changes.changed().await.unwrap();
            }
        };
        tokio::time::timeout(LIMIT, finished).await.expect("a cópia não terminou")
    }

    /// Várias num toque só; as linhas saem em ordem de nome.
    async fn tap_all(&self, picks: &[(&str, &str)]) -> Vec<Value> {
        self.finish(SYNC, None, picks).await
    }

    /// Uma confirmação da pessoa, que precisa dar certo: tudo leva o lote `l1`.
    async fn confirm(&self, path: &str, picks: &[(&str, &str)]) {
        let rows = self.finish(path, Some(BATCH), picks).await;
        assert!(rows.iter().all(|row| row["state"] == "done"), "{rows:?}");
    }

    /// Desfaz o lote `l1` nesta, que é a principal, até o fim da parte dela.
    async fn undo(&self) {
        let (status, view) = self.ask(Method::POST, UNDO, Some(json!({"batch": BATCH}))).await;
        assert_eq!(status, 200, "{view}");
        self.round().await;
    }

    /// O estado do lote `l1` nesta máquina e o código de cada entrada que não voltou.
    async fn batch(&self) -> (String, Vec<(String, String)>) {
        let view = self.view().await;
        let found = view["batches"].as_array().unwrap().iter().find(|row| row["id"] == BATCH).unwrap_or_else(|| panic!("sem o lote: {view}")).clone();
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        let failures = found["failures"].as_array().unwrap().iter().map(|row| (text(&row["entry"]), text(&row["code"]))).collect();
        (text(&found["state"]), failures)
    }

    fn settings(&self, value: Value) {
        std::fs::write(self.path(".claude/settings.json"), value.to_string()).unwrap();
        self.st.main_machine.remeasure();
    }

    fn setting(&self, pointer: &str) -> Option<Value> {
        let raw = std::fs::read(self.path(".claude/settings.json")).ok()?;
        serde_json::from_slice::<Value>(&raw).unwrap().pointer(pointer).cloned()
    }

    async fn finish(&self, path: &str, batch: Option<&str>, picks: &[(&str, &str)]) -> Vec<Value> {
        let reply = self.send(path, batch, picks).await;
        self.ended(&reply["id"], picks).await
    }

    /// Vai até o fim do pedido `id`.
    async fn ended(&self, id: &Value, picks: &[(&str, &str)]) -> Vec<Value> {
        let mut changes = self.st.main_machine.changes();
        let finished = async {
            loop {
                changes.borrow_and_update();
                let view = self.view().await;
                let rows: Vec<Value> = view["syncs"].as_array().unwrap().iter().filter(|row| row["id"] == *id).cloned().collect();
                assert_eq!(rows.len(), picks.len());
                for (entry, keep) in picks {
                    assert!(rows.iter().any(|row| row["entry"] == *entry && row["keep"] == *keep), "{rows:?}");
                }
                if rows.iter().all(|row| row["state"] != "sending") {
                    return rows;
                }
                // Só a rodada daqui aplica o que a principal liberou; a versão daqui não depende dela.
                if picks.iter().all(|(_, keep)| *keep == "here") { changes.changed().await.unwrap() } else { self.round().await }
            }
        };
        tokio::time::timeout(LIMIT, finished).await.expect("o toque não terminou")
    }

    async fn ask(&self, method: Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut request = reqwest::Client::new().request(method, format!("http://{}{path}", self.address)).bearer_auth("fixture-owner");
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        (response.status().as_u16(), serde_json::from_slice(&response.bytes().await.unwrap()).unwrap_or_default())
    }

    async fn view(&self) -> Value {
        let (status, view) = self.ask(Method::GET, "/api/main-machine", None).await;
        assert_eq!(status, 200, "{view}");
        view
    }

    async fn choose(&self, main: &str, apart: &[&str]) {
        let (status, view) = self.ask(Method::PUT, "/api/main-machine", Some(json!({"main": main, "apart": apart, "known": 0}))).await;
        assert_eq!((status, &view["choice"]["main"]), (200, &json!(main)));
        relay(&self.st).await;
    }

    /// As rodadas que o ciclo faria em seguida, sem a espera entre elas.
    async fn round(&self) {
        for _ in 0..4 {
            if !sync(&self.st).await {
                return;
            }
        }
        panic!("a rodada não assenta: {}", self.view().await);
    }

    /// O pacote da regra desta máquina, como outra o recebe.
    async fn packed(&self) -> String {
        let response = reqwest::Client::new()
            .get(format!(
                "http://{}/api/config-sync/bundle?items=claude_instructions&keys=%7B%22claude_instructions%22%3A%5B%22rules%2Fa.md%22%5D%7D",
                self.address
            ))
            .bearer_auth("fixture-owner")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        base64::engine::general_purpose::STANDARD.encode(response.bytes().await.unwrap())
    }
}

/// `a` é a principal; `b` e `c` seguem.
async fn three() -> (Machine, Machine, Machine) {
    let (a, b, c) = (Machine::new("a").await, Machine::new("b").await, Machine::new("c").await);
    let all = [("a", a.address), ("b", b.address), ("c", c.address)];
    for machine in [&a, &b, &c] {
        machine.knows(&all);
    }
    a.choose("a", &[]).await;
    (a, b, c)
}

async fn pair() -> (Machine, Machine) {
    let (a, b) = (Machine::new("a").await, Machine::new("b").await);
    a.knows(&[("b", b.address)]);
    b.knows(&[("a", a.address)]);
    a.choose("a", &[]).await;
    (a, b)
}

/// As diferenças do estado, como entrada e tipo.
fn kinds(view: &Value) -> Vec<(&str, &str)> {
    let rows = view["differences"].as_array().unwrap();
    rows.iter().map(|row| (row["entry"].as_str().unwrap(), row["kind"].as_str().unwrap())).collect()
}

fn difference(view: &Value, entry: &str) -> Option<Value> {
    view["differences"].as_array().unwrap().iter().find(|row| row["entry"] == entry).cloned()
}

/// O caminho até `to` por um intermediário, que chama `before` com a rota de cada pedido antes de repassá-lo; com `false`,
/// o pedido não chega lá.
async fn through(to: SocketAddr, before: impl Fn(&str) -> bool + Clone + Send + Sync + 'static) -> (SocketAddr, Running) {
    between(to, before, |_, reply| reply).await
}

/// Como `through`, e cada resposta volta como `after` a deixar.
async fn between(
    to: SocketAddr,
    before: impl Fn(&str) -> bool + Clone + Send + Sync + 'static,
    after: impl Fn(&str, Vec<u8>) -> Vec<u8> + Clone + Send + Sync + 'static,
) -> (SocketAddr, Running) {
    let forward = move |request: axum::extract::Request| {
        let (before, after) = (before.clone(), after.clone());
        async move {
            let (parts, body) = request.into_parts();
            let path = parts.uri.path().to_owned();
            if !before(&path) {
                return (reqwest::StatusCode::SERVICE_UNAVAILABLE, [("content-type", "application/json")], Default::default());
            }
            let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
            let sent = reqwest::Client::new()
                .request(parts.method, format!("http://{to}{}", parts.uri))
                .header("authorization", parts.headers["authorization"].clone())
                .header("content-type", "application/json")
                .body(body)
                .send()
                .await
                .unwrap();
            let status = sent.status();
            (status, [("content-type", "application/json")], after(&path, sent.bytes().await.unwrap().to_vec()))
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = axum::Router::new().fallback(forward);
    (address, Running(tokio::spawn(async move { axum::serve(listener, router).await.unwrap() })))
}

fn found(dir: &Path, text: &str) -> bool {
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|entry| {
        let path = entry.path();
        if path.is_dir() { found(&path, text) } else { std::fs::read_to_string(&path).is_ok_and(|content| content == text) }
    })
}

#[tokio::test]
async fn a_change_on_any_machine_reaches_the_three() {
    let (a, b, c) = three().await;
    a.edit("1");
    a.prefer(json!({"finish_min_seconds": 42}));
    b.round().await;
    c.round().await;
    assert_eq!((b.text().as_deref(), c.text().as_deref()), (Some("1"), Some("1")));
    assert_eq!(b.preferences()["finish_min_seconds"], 42);
    b.edit("2");
    b.prefer(json!({"finish_min_seconds": 50}));
    b.round().await;
    assert_eq!((a.text().as_deref(), &a.preferences()["finish_min_seconds"]), (Some("2"), &json!(50)));
    c.round().await;
    assert_eq!((c.text().as_deref(), &c.preferences()["finish_min_seconds"]), (Some("2"), &json!(50)));
    let view = c.view().await;
    assert_eq!((&view["role"], &view["machine"], &view["main_known"], &view["error"]), (&json!("follower"), &json!("c"), &json!(true), &Value::Null));
    assert_eq!(view["steps"], json!({"settings": "done", "keys": "done", "rules": "done"}));
    assert!(view["synced_at"].as_i64().is_some_and(|at| at > 0), "{view}");
    assert_eq!((&view["conflicts"], &view["failures"]), (&json!([]), &json!([])));
}

#[tokio::test]
async fn the_main_one_wins_when_both_changed_and_the_other_text_goes_to_the_backup() {
    let (a, b) = pair().await;
    a.edit("1");
    b.round().await;
    a.edit("da principal");
    b.edit("da outra");
    b.round().await;
    assert_eq!((a.text().as_deref(), b.text().as_deref()), (Some("da principal"), Some("da principal")));
    let view = b.view().await;
    let conflict = &view["conflicts"][0];
    assert_eq!((&conflict["entry"], &conflict["reason"]), (&json!(RULE), &json!("both")));
    assert!(found(Path::new(conflict["backup"].as_str().unwrap()), "da outra"), "{conflict}");
    let at = conflict["at"].as_i64().unwrap();
    let seen = |at: i64| Some(json!({"seen": [{"entry": RULE, "at": at}]}));
    let kept = b.ask(Method::POST, "/api/main-machine/conflicts/seen", seen(at - 1)).await.1;
    assert_eq!(kept["conflicts"].as_array().map(Vec::len), Some(1), "só o conflito que a pessoa viu sai");
    let cleared = b.ask(Method::POST, "/api/main-machine/conflicts/seen", seen(at)).await.1;
    assert_eq!(cleared["conflicts"], json!([]));
}

#[tokio::test]
async fn an_edit_made_with_the_main_machine_off_goes_when_it_returns() {
    let (a, b) = pair().await;
    b.knows(&[("a", crate::refused_address())]);
    b.round().await;
    assert_eq!(b.view().await["error"], "main_machine_main_unreachable", "nunca a alcançou");
    b.knows(&[("a", a.address)]);
    a.edit("1");
    b.round().await;
    b.knows(&[("a", crate::refused_address())]);
    b.edit("2");
    b.round().await;
    let view = b.view().await;
    assert_eq!((&view["error"], &view["steps"]["rules"]), (&json!("main_machine_main_offline"), &json!("waiting")));
    assert_eq!((a.text().as_deref(), b.text().as_deref()), (Some("1"), Some("2")));
    b.knows(&[("a", a.address)]);
    b.round().await;
    assert_eq!(a.text().as_deref(), Some("2"));
    assert_eq!(b.view().await["error"], Value::Null);
}

#[tokio::test]
async fn a_main_machine_reinstalled_with_the_same_name_erases_nothing() {
    let (a, b) = pair().await;
    a.edit("1");
    b.round().await;
    std::fs::remove_file(hangar_main_machine::state_path(a.home.path())).unwrap();
    std::fs::remove_file(a.path(".claude/rules/a.md")).unwrap();
    b.round().await;
    assert_eq!((a.text(), b.text().as_deref()), (None, Some("1")));
    assert_eq!(kinds(&b.view().await), [(RULE, "only_here")]);
}

#[tokio::test]
async fn an_unreadable_file_on_either_side_changes_nothing_on_the_other() {
    let (a, b) = pair().await;
    a.prefer(json!({"finish_min_seconds": 42}));
    b.round().await;
    let broken = "{\"finish_min_seconds\": 4";
    std::fs::write(a.path(".claude/runtime-config.json"), broken).unwrap();
    b.round().await;
    assert_eq!(b.preferences()["finish_min_seconds"], 42);
    let view = b.view().await;
    assert!(view["failures"].as_array().unwrap().iter().any(|row| row["entry"] == "hangar_prefs"), "{view}");
    assert_eq!(view["steps"]["settings"], "failed");
    a.prefer(json!({"finish_min_seconds": 43}));
    std::fs::write(b.path(".claude/runtime-config.json"), broken).unwrap();
    b.round().await;
    assert_eq!(a.preferences()["finish_min_seconds"], 43);
    assert_eq!(std::fs::read_to_string(b.path(".claude/runtime-config.json")).unwrap(), broken);
}

#[tokio::test]
async fn what_changed_on_the_main_machine_after_the_decision_is_not_written_over() {
    let (a, b) = pair().await;
    a.edit("1");
    b.round().await;
    b.edit("2");
    let bundle = b.packed().await;
    let deposit = json!({"machine": "b", "version": "", "expected": {RULE: "o hash de antes"}, "bundle": bundle});
    let (status, reply) = a.ask(Method::POST, "/api/main-machine/deposit", Some(deposit)).await;
    assert_eq!((status, &reply["outcomes"]), (200, &json!({RULE: {"status": "stale"}})));
    assert_eq!(reply["choice"]["main"], "a");
    assert_eq!(a.text().as_deref(), Some("1"));
}

#[tokio::test]
async fn only_what_travels_by_itself_enters_by_the_deposit() {
    let (a, b) = pair().await;
    b.edit("2");
    let deposit = json!({"machine": "b", "expected": {"claude_skills/x": null}, "bundle": b.packed().await});
    let (status, reply) = a.ask(Method::POST, "/api/main-machine/deposit", Some(deposit)).await;
    assert_eq!((status, &reply["detail"]["code"]), (422, &json!("main_machine_not_automatic")));
}

#[tokio::test]
async fn a_machine_that_was_off_when_the_main_one_changed_finds_the_new_one() {
    let (a, b, c) = three().await;
    a.edit("1");
    b.round().await;
    c.round().await;
    let off = crate::refused_address();
    a.knows(&[("b", b.address), ("c", off)]);
    b.knows(&[("a", a.address), ("c", off)]);
    b.choose("b", &[]).await;
    b.edit("2");
    a.round().await;
    assert_eq!(a.text().as_deref(), Some("2"), "a que era a principal agora segue");
    assert_eq!(c.view().await["choice"]["main"], "a");
    c.round().await;
    assert_eq!(c.view().await["choice"]["main"], "b", "a antiga principal contou quem é a nova");
    assert_eq!(c.text().as_deref(), Some("2"));
}

#[tokio::test]
async fn an_old_backup_restored_on_the_main_machine_does_not_revert_the_others() {
    let (a, b) = pair().await;
    a.edit("1");
    b.round().await;
    let file = hangar_main_machine::state_path(a.home.path());
    let state = std::fs::read(&file).unwrap();
    a.edit("2");
    b.round().await;
    assert_eq!(b.text().as_deref(), Some("2"));
    std::fs::write(&file, state).unwrap();
    a.edit("1");
    // Antes de a outra perguntar, a principal já andou mais passos do que tinha dado até o backup.
    for seconds in 40..44 {
        a.prefer(json!({"finish_min_seconds": seconds}));
        a.round().await;
    }
    b.round().await;
    assert_eq!((a.text().as_deref(), b.text().as_deref()), (Some("1"), Some("2")));
    assert!(kinds(&b.view().await).contains(&(RULE, "changed")));
}

#[tokio::test]
async fn a_machine_that_was_apart_receives_again_without_overwriting_the_others() {
    let (a, b) = pair().await;
    a.edit("da principal");
    a.prefer(json!({"finish_min_seconds": 42}));
    b.round().await;
    a.choose("a", &["b"]).await;
    b.edit("só da separada");
    b.prefer(json!({"finish_min_seconds": 50}));
    std::fs::write(b.path(".claude/rules/b.md"), "só da separada também").unwrap();
    b.round().await;
    a.choose("a", &[]).await;
    b.round().await;
    assert_eq!((a.text().as_deref(), b.text().as_deref()), (Some("da principal"), Some("da principal")));
    assert_eq!((&a.preferences()["finish_min_seconds"], &b.preferences()["finish_min_seconds"]), (&json!(42), &json!(42)));
    let view = b.view().await;
    assert_eq!(kinds(&view), [("claude_instructions/rules/b.md", "only_here")]);
    assert!(view["conflicts"].as_array().unwrap().iter().all(|row| row["reason"] == "first"), "{view}");
    assert!(found(Path::new(view["conflicts"][0]["backup"].as_str().unwrap()), "só da separada"), "{view}");
}

#[tokio::test]
async fn a_chosen_name_nobody_answers_by_counts_as_no_choice() {
    let (a, b) = pair().await;
    a.edit("1");
    b.round().await;
    // Trocado por fora do Hangar: a escolha continua com o nome velho, e o endereço continua o mesmo.
    a.st.set_server_id("outro".into());
    assert!(!sync(&b.st).await, "não adianta repetir antes da volta");
    let view = b.view().await;
    assert_eq!((&view["error"], &view["main_known"]), (&json!("main_machine_main_unknown"), &json!(false)));
    a.st.set_server_id("a".into());
    b.round().await;
    let view = b.view().await;
    assert_eq!((&view["error"], &view["main_known"]), (&Value::Null, &json!(true)));
}

#[tokio::test]
async fn renaming_the_main_machine_keeps_what_was_still_to_send() {
    let (a, b) = pair().await;
    a.edit("1");
    b.round().await;
    std::fs::write(b.path(".claude/rules/b.md"), "nova").unwrap();
    a.knows(&[]);
    assert_eq!(a.ask(Method::PUT, "/api/peers/identificador", Some(json!({"identificador": "nova"}))).await.0, 200);
    a.knows(&[("b", b.address)]);
    relay(&a.st).await;
    b.knows(&[("nova", a.address)]);
    b.round().await;
    assert_eq!(std::fs::read_to_string(a.path(".claude/rules/b.md")).unwrap(), "nova");
    assert!(kinds(&b.view().await).is_empty());
}

#[tokio::test]
async fn a_refusal_ends_when_the_person_solves_it_here() {
    let (a, b) = pair().await;
    let row = |id: &str| json!({"id": id, "kind": "openai", "name": "", "base_url": format!("https://{id}.example/v1"), "api_key": "", "model": ""});
    let whisper = json!({"id": "w", "kind": "whisper_cpp", "executable_path": "/w", "model_path": "/m"});
    a.prefer(json!({"transcription_providers": (0..10).map(|n| row(&format!("t{n}"))).collect::<Vec<_>>()}));
    b.prefer(json!({"transcription_providers": [whisper, row("meu")]}));
    // Na segunda rodada nada mudou de nenhum lado: a recusa já está guardada.
    b.round().await;
    b.round().await;
    let refused = json!([{"entry": "hangar_prefs/service:transcription", "code": "config_sync_pref_rejected"}]);
    assert_eq!(b.view().await["failures"], refused, "dez da principal e o daqui passam do limite");
    b.prefer(json!({"transcription_providers": [row("meu")]}));
    b.round().await;
    assert_eq!(b.view().await["failures"], json!([]));
    assert_eq!(b.preferences()["transcription_providers"], a.preferences()["transcription_providers"]);
}

/// O cadastro de chaves gravado: os ids e os vínculos.
fn registry(machine: &Machine) -> (BTreeSet<String>, Value) {
    let saved: Value = serde_json::from_slice(&std::fs::read(machine.path(".hangar/api-keys.json")).unwrap()).unwrap();
    let ids = saved["keys"].as_array().unwrap().iter().map(|key| key["id"].as_str().unwrap().to_owned()).collect();
    (ids, saved["bindings"].clone())
}

#[tokio::test]
async fn a_key_arrives_with_its_service_and_a_key_both_had_ends_with_one_id() {
    let service = |secret: &str| json!({"llm_base_url": "https://api.groq.com/openai/v1", "llm_api_key": secret, "llm_model": "um"});
    for both in [false, true] {
        let (a, b) = pair().await;
        a.prefer(service("gsk_primeira"));
        if both {
            b.prefer(service("gsk_primeira"));
            // As duas migram antes de se falarem: cada uma dá à chave um id próprio.
            for machine in [&a, &b] {
                assert_eq!(machine.ask(Method::GET, "/api/api-keys", None).await.0, 200);
            }
            assert_ne!(registry(&a).0, registry(&b).0);
        }
        b.round().await;
        assert_eq!(registry(&a), registry(&b), "nas duas antes: {both}");
        assert_eq!((registry(&b).0.len(), &b.preferences()["llm_api_key"]), (1, &json!("gsk_primeira")));
        let view = b.view().await;
        assert_eq!((&view["failures"], &view["conflicts"]), (&json!([]), &json!([])));
    }
}

#[tokio::test]
async fn an_older_version_does_not_send_what_it_would_cut() {
    use hangar_placement::{PlacementConfig, UiMode, store};
    let a = Machine::with("a", MainMachine::with_version("0.5.1.101")).await;
    let b = Machine::with("b", MainMachine::with_version("0.5.1.100")).await;
    a.knows(&[("b", b.address)]);
    b.knows(&[("a", a.address)]);
    a.choose("a", &[]).await;
    b.round().await;
    store::save(b.home.path(), &PlacementConfig { ui_mode: UiMode::Ask, ..Default::default() }).unwrap();
    b.auto_hide(json!({"enabled": true, "after_minutes": 60}));
    b.edit("isto vai");
    b.round().await;
    let refused = |entry: &str| json!({"entry": entry, "code": "main_machine_older_version"});
    assert_eq!(b.view().await["failures"], json!([refused("hangar_prefs/placement"), refused(AUTO_HIDE)]));
    assert_eq!(a.hiding(), None);
    assert!(!store::path(a.home.path()).exists());
    assert_eq!(a.text().as_deref(), Some("isto vai"));
}

#[tokio::test]
async fn an_edit_in_the_middle_of_a_round_is_not_lost() {
    // Trazendo, a edição é daqui; mandando, é da principal.
    for (route, taking) in [("/api/config-sync/bundle", true), ("/api/main-machine/deposit", false)] {
        let (a, b) = pair().await;
        a.edit("1");
        b.round().await;
        let (editing, other) = if taking { (&b, &a) } else { (&a, &b) };
        other.edit("a mudança que viaja");
        let (rule, done) = (editing.path(".claude/rules/a.md"), Arc::new(AtomicBool::new(false)));
        let (address, _between) = through(a.address, move |path| {
            if path == route && !done.swap(true, Ordering::SeqCst) {
                std::fs::write(&rule, "escrita no meio").unwrap();
            }
            true
        })
        .await;
        b.knows(&[("a", address)]);
        b.round().await;
        let (wins, loses) = if taking { ("a mudança que viaja", "escrita no meio") } else { ("escrita no meio", "a mudança que viaja") };
        assert_eq!((a.text().as_deref(), b.text().as_deref()), (Some(wins), Some(wins)), "{route}");
        let view = b.view().await;
        assert!(found(Path::new(view["conflicts"][0]["backup"].as_str().unwrap()), loses), "{route}: {view}");
    }
}

#[tokio::test]
async fn a_machine_kept_apart_neither_receives_nor_sends() {
    let (a, b, c) = three().await;
    a.choose("a", &["b"]).await;
    a.edit("da principal");
    b.edit("da separada");
    let bundle = b.packed().await;
    b.round().await;
    c.round().await;
    assert_eq!((a.text().as_deref(), b.text().as_deref(), c.text().as_deref()), (Some("da principal"), Some("da separada"), Some("da principal")));
    assert_eq!(b.view().await["role"], "apart");
    let (status, refused) = a.ask(Method::GET, "/api/main-machine/entries?machine=b&revision=", None).await;
    assert_eq!((status, &refused["detail"]["code"]), (409, &json!("main_machine_apart")));
    assert_eq!(refused["detail"]["params"]["choice"]["apart"], json!(["b"]), "quem pede aprende por aqui que ficou separada");
    let deposit = json!({"machine": "b", "expected": {RULE: null}, "bundle": bundle});
    assert_eq!(a.ask(Method::POST, "/api/main-machine/deposit", Some(deposit.clone())).await.1["detail"]["code"], "main_machine_apart");
    assert_eq!(c.ask(Method::POST, "/api/main-machine/deposit", Some(deposit)).await.1["detail"]["code"], "main_machine_not_main");
    assert_eq!(a.text().as_deref(), Some("da principal"));
}

#[tokio::test]
async fn a_new_identifier_keeps_the_role_of_the_machine() {
    let (a, b) = pair().await;
    let rename = |to: &str| Some(json!({"identificador": to}));
    // O anúncio do nome aos pares é outra história: aqui só a escolha.
    a.knows(&[]);
    assert_eq!(a.ask(Method::PUT, "/api/peers/identificador", rename("nova")).await.0, 200);
    assert_eq!(a.view().await["role"], "main");
    a.knows(&[("b", b.address)]);
    relay(&a.st).await;
    b.knows(&[("nova", a.address)]);
    a.edit("1");
    b.round().await;
    assert_eq!(b.text().as_deref(), Some("1"));
    a.choose("nova", &["b"]).await;
    b.knows(&[]);
    assert_eq!(b.ask(Method::PUT, "/api/peers/identificador", rename("outra")).await.0, 200);
    let view = b.view().await;
    assert_eq!((&view["role"], &view["choice"]["apart"]), (&json!("apart"), &json!(["outra"])));
}

#[tokio::test]
async fn a_main_machine_without_the_route_asks_for_an_update() {
    let b = Machine::new("b").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let old = axum::Router::new()
        .fallback(|| async { (axum::http::StatusCode::NOT_FOUND, [("content-type", "application/json")], r#"{"detail":"Not Found"}"#) });
    let _old = Running(tokio::spawn(async move { axum::serve(listener, old).await.unwrap() }));
    b.knows(&[("a", address)]);
    b.choose("a", &[]).await;
    b.edit("1");
    b.round().await;
    let view = b.view().await;
    assert_eq!((&view["error"], &view["steps"]["rules"]), (&json!("main_machine_outdated"), &json!("waiting")));
    b.knows(&[]);
    b.round().await;
    let view = b.view().await;
    assert_eq!((&view["error"], &view["main_known"]), (&json!("main_machine_not_linked"), &json!(false)));
}

#[tokio::test]
async fn only_the_owner_touches_the_main_machine() {
    let a = Machine::new("a").await;
    let paths = [
        (Method::GET, "/api/main-machine"),
        (Method::PUT, "/api/main-machine"),
        (Method::GET, "/api/main-machine/entries"),
        (Method::POST, "/api/main-machine/deposit"),
        (Method::POST, "/api/main-machine/wake"),
        (Method::POST, "/api/main-machine/conflicts/seen"),
        (Method::GET, "/api/main-machine/heavy"),
        (Method::POST, "/api/main-machine/heavy"),
        (Method::POST, "/api/main-machine/heavy/copy"),
        (Method::POST, SYNC),
        (Method::POST, COPY),
        (Method::POST, SEND),
        (Method::POST, "/api/main-machine/heavy/send"),
        (Method::GET, GIT_LOGIN),
        (Method::POST, GIT_LOGIN),
        (Method::POST, "/api/main-machine/git-login/deliver"),
        (Method::POST, IGNORE),
        (Method::POST, UNDO),
    ];
    for (method, path) in paths {
        let request = reqwest::Client::new().request(method, format!("http://{}{path}", a.address)).json(&json!({"main": "a"}));
        assert_eq!(request.send().await.unwrap().status(), 401, "{path}");
    }
    assert_eq!(a.view().await["choice"], Value::Null);
    let (status, refused) = a.ask(Method::PUT, "/api/main-machine", Some(json!({"main": " "}))).await;
    assert_eq!((status, &refused["detail"]["code"]), (422, &json!("main_machine_invalid")));
}

#[tokio::test]
async fn a_skill_of_one_machine_goes_to_the_others_only_with_a_tap() {
    let (a, b, c) = three().await;
    c.round().await;
    b.teach("1");
    b.round().await;
    assert_eq!(a.skill(), None, "nada vai sem o toque");
    let shown = difference(&b.view().await, SKILL).unwrap();
    let version = shown["version"].as_str().unwrap();
    assert_eq!(version.len(), 12);
    assert_eq!(shown, json!({"entry": SKILL, "kind": "only_here", "name": "x", "can_delete": true, "version": version, "main_version": null, "about": "1"}));
    // O mesmo conteúdo em outra máquina tem a mesma versão, e outro conteúdo, outra.
    for (text, same) in [("1", true), ("2", false)] {
        c.teach(text);
        c.round().await;
        assert_eq!(difference(&c.view().await, SKILL).unwrap()["version"] == version, same);
    }
    std::fs::remove_dir_all(c.path(".claude/skills/x")).unwrap();
    c.st.main_machine.remeasure();
    // A terceira está desligada na hora do toque.
    c.knows(&[("a", crate::refused_address())]);
    assert_eq!(b.tap(SKILL, "here").await["state"], "done");
    c.round().await;
    assert_eq!((a.skill().as_deref(), c.skill()), (Some("1"), None));
    c.knows(&[("a", a.address)]);
    c.round().await;
    assert_eq!(c.skill().as_deref(), Some("1"));
    b.round().await;
    for machine in [&b, &c] {
        assert_eq!(difference(&machine.view().await, SKILL), None);
    }
}

#[tokio::test]
async fn copying_what_is_missing_keeps_the_version_of_a_machine_that_was_off() {
    let (a, b, c) = three().await;
    b.teach("de b");
    c.teach("de c");
    for machine in [&b, &c] {
        machine.round().await;
    }
    c.knows(&[("a", crate::refused_address())]);
    assert_eq!(b.copy_missing(SKILL).await["state"], "done");
    c.knows(&[("a", a.address)]);
    c.round().await;
    assert_eq!((a.skill().as_deref(), c.skill().as_deref()), (Some("de b"), Some("de c")));
    let view = c.view().await;
    assert_eq!(difference(&view, SKILL).unwrap()["kind"], "changed", "a pessoa escolhe depois");
    assert_eq!(view["conflicts"], json!([]));
}

#[tokio::test]
async fn what_is_sent_to_one_machine_stays_off_the_others_and_is_undone() {
    let (a, b, c) = three().await;
    a.teach("1");
    for machine in [&b, &c] {
        machine.round().await;
        assert_eq!(difference(&machine.view().await, SKILL).unwrap()["kind"], "only_main");
    }
    b.confirm(SEND, &[(SKILL, "main")]).await;
    c.round().await;
    assert_eq!((b.skill().as_deref(), c.skill()), (Some("1"), None));
    assert_eq!(difference(&c.view().await, SKILL).unwrap()["kind"], "only_main", "a pergunta da outra continua");
    // Já acertada, a mudança seguinte da principal chega sozinha.
    a.teach("2");
    b.round().await;
    assert_eq!(b.skill().as_deref(), Some("2"));
    c.round().await;
    c.confirm(SEND, &[(SKILL, "main")]).await;
    a.undo().await;
    c.round().await;
    assert_eq!((a.skill().as_deref(), c.skill()), (Some("2"), None));
}

#[tokio::test]
async fn only_the_version_of_the_main_machine_is_sent_to_one() {
    let (a, b) = pair().await;
    b.teach("1");
    b.round().await;
    for (machine, keep) in [(&b, "here"), (&b, "delete"), (&a, "main")] {
        let body = json!({"entries": [{"entry": SKILL, "keep": keep}]});
        assert_eq!(machine.ask(Method::POST, SEND, Some(body)).await.0, 422, "{keep}");
    }
}

#[tokio::test]
async fn why_an_entry_did_not_enter_is_shown_until_it_enters() {
    let (a, b) = pair().await;
    a.teach("1");
    b.round().await;
    let failed = hangar_main_machine::Failed { code: "config_sync_io".into(), detail: Some("cheio".into()) };
    hangar_main_machine::update_state(b.home.path(), |state| drop(state.failed.insert(SKILL.into(), failed))).unwrap();
    assert_eq!(b.view().await["syncs"], json!([{"state": "failed", "code": "config_sync_io", "detail": "cheio", "id": "", "entry": SKILL, "keep": "main", "name": "x"}]));
    b.confirm(SEND, &[(SKILL, "main")]).await;
    assert!(hangar_main_machine::load_state(b.home.path()).unwrap().failed.is_empty());
}

#[tokio::test]
async fn a_git_login_goes_from_the_main_machine_and_no_app_reply_carries_it() {
    let (a, b) = pair().await;
    std::fs::write(a.path(".gitconfig"), "[credential]\n\thelper = store\n").unwrap();
    std::fs::write(a.path(".git-credentials"), format!("https://{}:{}@git.example\n", "dona", "segredo")).unwrap();
    std::fs::create_dir_all(a.path(".claude/plugins")).unwrap();
    let shops = json!({"loja": {"source": {"source": "git", "url": "https://git.example/dona/loja.git"}}, "pasta": {"source": {"source": "directory", "path": "/x"}}});
    std::fs::write(a.path(".claude/plugins/known_marketplaces.json"), shops.to_string()).unwrap();
    assert_eq!(a.ask(Method::GET, GIT_LOGIN, None).await, (200, json!({"sites": [{"site": "git.example", "ready": true}]})));
    let there = format!("{GIT_LOGIN}?sites=git.example");
    assert_eq!(b.ask(Method::GET, &there, None).await.1["sites"][0]["ready"], false);
    let (status, reply) = b.ask(Method::POST, GIT_LOGIN, Some(json!({"site": "outro.example"}))).await;
    assert_eq!((status, &reply["detail"]["code"]), (409, &json!("main_machine_git_login_missing")));
    assert_eq!(b.ask(Method::POST, GIT_LOGIN, Some(json!({"site": "git.example"}))).await, (200, json!({"stored": true})));
    assert_eq!(b.ask(Method::GET, &there, None).await.1["sites"][0]["ready"], true);
    assert!(std::fs::read_to_string(b.path(".git-credentials")).unwrap().contains("segredo"));
    // A principal não busca login em ninguém.
    assert_eq!(a.ask(Method::POST, GIT_LOGIN, Some(json!({"site": "git.example"}))).await.0, 422);
}

#[tokio::test]
async fn a_main_one_that_cannot_copy_only_what_is_missing_refuses() {
    let (a, b) = pair().await;
    b.teach("de b");
    b.round().await;
    // Um Hangar anterior não tem a rota da cópia.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let _old = Running(tokio::spawn(async move { axum::serve(listener, axum::Router::new()).await.unwrap() }));
    b.knows(&[("a", address)]);
    let row = b.copy_missing(SKILL).await;
    assert_eq!((&row["state"], &row["code"]), (&json!("failed"), &json!("main_machine_outdated")));
    assert_eq!(a.skill(), None);
}

#[tokio::test]
async fn a_difference_left_as_it_is_returns_when_a_side_changes() {
    let (_a, b) = pair().await;
    b.teach("1");
    b.round().await;
    let (status, view) = b.ask(Method::POST, "/api/main-machine/differences/ignore", Some(json!({"entries": [SKILL]}))).await;
    assert_eq!((status, difference(&view, SKILL)), (200, None));
    b.round().await;
    assert_eq!(difference(&b.view().await, SKILL), None);
    b.teach("2");
    b.round().await;
    assert_eq!(difference(&b.view().await, SKILL).unwrap()["kind"], "only_here");
}

#[tokio::test]
async fn what_was_left_as_it_is_can_be_asked_again_and_still_waits_for_the_person() {
    let (a, b) = pair().await;
    a.teach("1");
    b.round().await;
    let entries = json!({"entries": [SKILL]});
    let (_, view) = b.ask(Method::POST, "/api/main-machine/differences/ignore", Some(entries.clone())).await;
    assert_eq!((difference(&view, SKILL), &view["kept"]), (None, &json!([SKILL])));
    let (status, view) = b.ask(Method::POST, "/api/main-machine/differences/ask", Some(entries)).await;
    assert_eq!((status, &view["kept"]), (200, &json!([])));
    assert_eq!(difference(&view, SKILL).unwrap()["kind"], "only_main", "aparece antes da rodada seguinte");
    b.round().await;
    assert_eq!((difference(&b.view().await, SKILL).unwrap()["kind"].as_str(), b.skill()), (Some("only_main"), None));
}

#[tokio::test]
async fn the_chosen_version_wins_on_the_three_and_a_later_edit_is_not_undone() {
    let (a, b, c) = three().await;
    for (machine, text) in [(&a, "da principal"), (&b, "da b"), (&c, "da c")] {
        machine.teach(text);
    }
    // Só recebe a ordem quem já seguia a principal: para quem chega depois, ela é uma diferença.
    c.round().await;
    b.round().await;
    assert_eq!(difference(&b.view().await, SKILL).unwrap()["kind"], "changed");
    assert_eq!(b.tap(SKILL, "here").await["state"], "done");
    c.round().await;
    let skills = || [&a, &b, &c].map(|machine| machine.skill().unwrap());
    assert_eq!(skills(), ["da b", "da b", "da b"]);
    assert!(found(&a.path(BACKUPS), "da principal") && found(&c.path(BACKUPS), "da c"));
    // Em C ninguém tocou: a troca aparece, com o caminho do que havia.
    let lost = c.view().await["conflicts"][0].clone();
    assert_eq!((&lost["entry"], &lost["reason"]), (&json!(SKILL), &json!("release")));
    assert!(found(Path::new(lost["backup"].as_str().unwrap()), "da c"), "{lost}");
    c.teach("editada depois");
    c.round().await;
    assert_eq!(skills(), ["da b", "da b", "editada depois"]);
    assert_eq!(difference(&c.view().await, SKILL).unwrap()["kind"], "changed");
    assert_eq!(c.tap(SKILL, "main").await["state"], "done");
    assert_eq!(skills(), ["da b", "da b", "da b"]);
    assert_eq!(c.view().await["conflicts"], json!([lost]), "a troca pedida aqui não é conflito");
}

#[tokio::test]
async fn deleting_from_all_erases_on_each_one_and_keeps_a_copy() {
    let (a, b, c) = three().await;
    a.teach("1");
    c.teach("1");
    b.round().await;
    c.round().await;
    assert_eq!(difference(&b.view().await, SKILL).unwrap()["kind"], "only_main");
    assert_eq!(b.tap(SKILL, "delete").await["state"], "done");
    c.round().await;
    assert_eq!((a.skill(), b.skill(), c.skill()), (None, None, None));
    assert!(found(&a.path(BACKUPS), "1") && found(&c.path(BACKUPS), "1"));
    let erased = c.view().await["conflicts"][0].clone();
    assert_eq!((&erased["entry"], &erased["reason"]), (&json!(SKILL), &json!("delete")), "o apagado também se conta");
    c.teach("de novo");
    c.round().await;
    assert_eq!(c.skill().as_deref(), Some("de novo"), "a ordem de apagar vale uma vez");
}

#[tokio::test]
async fn what_a_script_brings_back_after_the_deletion_leaves_again_and_the_person_learns_who_did_it() {
    let (a, b) = pair().await;
    b.teach("da b");
    let script = b.path(".claude/hooks/traz.sh");
    std::fs::create_dir_all(script.parent().unwrap()).unwrap();
    std::fs::write(&script, "cp -r repo/x ~/.claude/skills/").unwrap();
    b.settings(json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "~/.claude/hooks/traz.sh &"}]}]}}));
    b.round().await;
    b.confirm(SYNC, &[(SKILL, "delete")]).await;
    assert_eq!(b.skill(), None);
    let copies = || std::fs::read_dir(b.path(BACKUPS)).unwrap().count();
    let before = copies();
    let mut told = Vec::new();
    for _ in 0..2 {
        b.teach("da b");
        b.round().await;
        let view = b.view().await;
        assert_eq!((a.skill(), b.skill(), difference(&view, SKILL)), (None, None, None));
        told.push(view["conflicts"][0].clone());
    }
    assert_eq!((&told[0]["entry"], &told[0]["returned"]), (&json!(SKILL), &json!(true)));
    assert_eq!(Path::new(told[0]["source"].as_str().unwrap()), script);
    assert_eq!(told[0], told[1], "o mesmo aviso não se repete a cada sessão");
    assert_eq!(copies(), before, "a cópia da primeira vez basta");
    assert!(found(&b.path(BACKUPS), "da b"));
}

#[tokio::test]
async fn deleting_what_the_main_machine_does_not_have_erases_it_on_the_others() {
    let (a, b, c) = three().await;
    b.teach("da b");
    c.teach("da c");
    b.round().await;
    c.round().await;
    assert_eq!(difference(&b.view().await, SKILL).unwrap()["kind"], "only_here");
    assert_eq!(b.tap(SKILL, "delete").await["state"], "done");
    assert_eq!((a.skill(), b.skill(), c.skill().as_deref()), (None, None, Some("da c")));
    c.round().await;
    assert_eq!(c.skill(), None);
    assert!(found(&b.path(BACKUPS), "da b") && found(&c.path(BACKUPS), "da c"));
    for machine in [&b, &c] {
        machine.round().await;
        assert_eq!((machine.skill(), difference(&machine.view().await, SKILL)), (None, None));
    }
}

#[tokio::test]
async fn a_settings_file_that_disappeared_comes_back_or_goes_as_a_whole() {
    let (a, b) = pair().await;
    let chosen = json!({"enabled": true, "after_minutes": 60, "sleep": {"enabled": true, "after_minutes": 120}});
    a.auto_hide(chosen.clone());
    b.round().await;
    assert_eq!(b.hiding(), Some(chosen.clone()));
    for (keep, left) in [("main", Some(chosen.clone())), ("delete", None)] {
        std::fs::remove_file(b.path(".hangar/session-auto-hide.json")).unwrap();
        b.round().await;
        assert_eq!(kinds(&b.view().await), [(AUTO_HIDE, "gone_here")]);
        let row = b.tap(AUTO_HIDE, keep).await;
        assert_eq!(row["state"], "done", "{row}");
        b.round().await;
        assert_eq!((a.hiding(), b.hiding()), (left.clone(), left), "{keep}");
        assert!(kinds(&b.view().await).is_empty(), "{keep}");
    }
}

#[tokio::test]
async fn deleting_from_all_works_when_the_main_machine_keeps_its_local_part() {
    let (a, b, c) = three().await;
    let entry = "hangar_prefs/service:transcription";
    let local = json!({"id": "w", "kind": "whisper_cpp", "executable_path": "/w", "model_path": "/m"});
    let cloud = json!({"id": "g", "kind": "openai", "name": "", "base_url": "https://api.groq.com/openai/v1", "api_key": "gsk_fila", "model": ""});
    a.prefer(json!({"transcription_providers": [local, cloud]}));
    b.round().await;
    c.round().await;
    let queue = |machine: &Machine| -> Vec<Value> {
        let rows = machine.preferences()["transcription_providers"].clone();
        rows.as_array().into_iter().flatten().map(|row| row["id"].clone()).collect()
    };
    assert_eq!((queue(&b), queue(&c)), (vec![json!("g")], vec![json!("g")]));
    b.prefer(json!({}));
    b.round().await;
    assert_eq!(difference(&b.view().await, entry).unwrap()["kind"], "gone_here");
    assert_eq!(b.tap(entry, "delete").await["state"], "done");
    c.round().await;
    assert_eq!((queue(&a), queue(&b), queue(&c)), (vec![json!("w")], vec![], vec![]));
}

#[tokio::test]
async fn an_order_that_ends_after_the_main_machine_changed_records_nothing() {
    use hangar_main_machine::{load_state, update_state};
    let (a, b) = pair().await;
    b.teach("da b");
    b.round().await;
    let home = b.home.path().to_owned();
    let (address, _between) = through(a.address, move |path| {
        if path == "/api/main-machine/heavy" {
            update_state(&home, |state| state.main_store = "outra".into()).unwrap();
        }
        true
    })
    .await;
    b.knows(&[("a", address)]);
    assert_eq!(b.tap(SKILL, "here").await["state"], "done");
    assert_eq!(a.skill().as_deref(), Some("da b"));
    let state = load_state(b.home.path()).unwrap();
    assert!(!state.base.contains_key(SKILL) && !state.applied.contains_key(SKILL), "{state:?}");
}

#[tokio::test]
async fn an_order_goes_again_when_the_connection_drops_once() {
    let (a, b) = pair().await;
    b.teach("da b");
    b.round().await;
    let dropped = Arc::new(AtomicBool::new(false));
    let once = dropped.clone();
    let (address, _between) = through(a.address, move |path| path != "/api/main-machine/heavy" || once.swap(true, Ordering::SeqCst)).await;
    b.knows(&[("a", address)]);
    assert_eq!(b.tap(SKILL, "here").await["state"], "done");
    assert!(dropped.load(Ordering::SeqCst));
    assert_eq!(a.skill().as_deref(), Some("da b"));
}

#[tokio::test]
async fn what_the_old_main_machine_released_is_not_what_the_new_one_releases() {
    let (a, b, c) = three().await;
    b.teach("da b");
    b.round().await;
    assert_eq!(b.tap(SKILL, "here").await["state"], "done");
    c.round().await;
    b.choose("b", &[]).await;
    c.teach("da c");
    for machine in [&b, &a, &c] {
        machine.round().await;
    }
    assert_eq!((a.skill().as_deref(), c.skill().as_deref()), (Some("da b"), Some("da c")));
    assert_eq!(difference(&c.view().await, SKILL).unwrap()["kind"], "changed");
    // Tocado na própria principal, vale a versão dela.
    assert_eq!(b.tap(SKILL, "main").await["state"], "done");
    c.round().await;
    assert_eq!(c.skill().as_deref(), Some("da b"));
}

#[tokio::test]
async fn a_tap_that_cannot_be_done_says_why_and_changes_nothing() {
    let (a, b) = pair().await;
    let settings = json!({"statusLine": {"type": "command", "command": "minha-barra"}}).to_string();
    std::fs::write(a.path(".claude/settings.json"), &settings).unwrap();
    a.st.main_machine.remeasure();
    b.round().await;
    let bar = "claude_hooks/statusLine";
    let shown = difference(&b.view().await, bar).unwrap();
    assert_eq!(shown["main_version"].as_str().map(str::len), Some(12));
    assert_eq!(shown, json!({"entry": bar, "kind": "only_main", "name": "statusLine", "can_delete": false, "version": null, "main_version": shown["main_version"]}));
    assert_eq!(b.tap(bar, "delete").await["code"], "config_sync_entry_unsupported");
    assert_eq!(b.tap(SKILL, "here").await["code"], "main_machine_no_difference");
    assert_eq!(std::fs::read_to_string(a.path(".claude/settings.json")).unwrap(), settings);
    for entries in [json!([]), json!([{"entry": "claude_accounts/x", "keep": "here"}]), json!([{"entry": SKILL, "keep": "outro"}]), json!([{"entry": SKILL, "keep": "delete", "missing": true}])] {
        let (status, refused) = b.ask(Method::POST, SYNC, Some(json!({"entries": entries}))).await;
        assert_eq!((status, &refused["detail"]["code"]), (422, &json!("main_machine_invalid")), "{entries}");
    }
    let job = format!("/api/main-machine/heavy?machine=b&id=nenhum&entry={SKILL}");
    assert_eq!(a.ask(Method::GET, &job, None).await.1["detail"]["code"], "main_machine_job_unknown");
    assert_eq!(b.ask(Method::GET, &job, None).await.1["detail"]["code"], "main_machine_not_main");
}

#[tokio::test]
async fn a_release_that_never_fits_ends_as_a_failure() {
    let (a, b) = pair().await;
    a.teach("da principal");
    b.teach("0");
    b.round().await;
    let skill = b.path(".claude/skills/x/SKILL.md");
    let edits = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let seen = edits.clone();
    // Cada vez que a versão da principal vem, a daqui já mudou.
    let (address, _between) = through(a.address, move |path| {
        if path == "/api/config-sync/bundle" {
            std::fs::write(&skill, format!("edição {}", edits.fetch_add(1, Ordering::SeqCst))).unwrap();
        }
        true
    })
    .await;
    b.knows(&[("a", address)]);
    let row = b.tap(SKILL, "main").await;
    assert_eq!((&row["state"], &row["code"]), (&json!("failed"), &json!("config_sync_item_changed")));
    let tries = seen.load(Ordering::SeqCst);
    assert_eq!(b.skill(), Some(format!("edição {}", tries - 1)));
    b.round().await;
    assert_eq!(seen.load(Ordering::SeqCst), tries, "só outro toque tenta de novo");
}

#[cfg(unix)]
#[tokio::test]
async fn a_hook_and_its_script_go_in_the_same_tap() {
    let (a, b, c) = three().await;
    for (machine, text) in [(&a, "velho"), (&b, "novo"), (&c, "velho")] {
        machine.teach(text);
    }
    b.hook();
    c.round().await;
    b.round().await;
    let rows = b.tap_all(&[(HOOK, "here"), (SKILL, "here")]).await;
    assert!(rows.iter().all(|row| row["state"] == "done"), "{rows:?}");
    c.round().await;
    for machine in [&a, &c] {
        assert_eq!((machine.skill().as_deref(), machine.hooked()), (Some("novo"), true));
    }
    let view = c.view().await;
    assert!(view["syncs"].as_array().unwrap().iter().all(|row| row["state"] == "done"), "{view}");
}

#[cfg(unix)]
#[tokio::test]
async fn everything_shown_goes_at_once_even_with_the_script_of_a_hook() {
    let (a, b) = pair().await;
    std::fs::create_dir_all(b.path(".claude/hooks")).unwrap();
    std::fs::create_dir_all(b.path("bin")).unwrap();
    let scripts = [".claude/hooks/aviso.sh", "bin/gate.sh"];
    let commands: Vec<Value> = scripts
        .iter()
        .map(|script| {
            std::fs::write(b.path(script), "#!/bin/sh\n").unwrap();
            json!({"type": "command", "command": b.path(script).display().to_string()})
        })
        .collect();
    std::fs::write(b.path(".claude/settings.json"), json!({"hooks": {"Stop": [{"hooks": commands}]}}).to_string()).unwrap();
    b.st.main_machine.remeasure();
    b.round().await;
    let view = b.view().await;
    let shown: Vec<(&str, &str)> = kinds(&view).into_iter().map(|(entry, _)| (entry, "here")).collect();
    assert_eq!(shown, [("claude_hooks/hooks/aviso.sh", "here"), (HOOK, "here")], "cada script uma vez, ou junto do hook");
    let rows = b.tap_all(&shown).await;
    assert!(rows.iter().all(|row| row["state"] == "done"), "{rows:?}");
    assert!(scripts.iter().all(|script| a.path(script).exists()));
    b.round().await;
    assert!(kinds(&b.view().await).is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn a_hook_goes_with_the_script_chosen_in_the_same_tap() {
    let (a, b) = pair().await;
    a.teach("da principal");
    b.teach("da b");
    b.hook();
    b.round().await;
    let rows = b.tap_all(&[(HOOK, "here"), (SKILL, "main")]).await;
    assert!(rows.iter().all(|row| row["state"] == "done"), "{rows:?}");
    assert_eq!((a.skill().as_deref(), b.skill().as_deref()), (Some("da principal"), Some("da principal")));
    assert!(a.hooked());
}

#[cfg(unix)]
#[tokio::test]
async fn a_hook_only_for_who_lacks_it_waits_for_the_script_chosen_in_the_same_request() {
    let (a, b) = pair().await;
    a.teach("da principal");
    b.teach("da b");
    b.hook();
    b.round().await;
    let view = b.view().await;
    let shown = |entry: &str, field: &str| difference(&view, entry).unwrap()[field].clone();
    let entries = json!([
        {"entry": HOOK, "keep": "here", "missing": true, "version": shown(HOOK, "version")},
        {"entry": SKILL, "keep": "main", "version": shown(SKILL, "version"), "main_version": shown(SKILL, "main_version")},
    ]);
    let (status, reply) = b.ask(Method::POST, SYNC, Some(json!({"entries": entries, "batch": BATCH}))).await;
    assert_eq!(status, 200, "{reply}");
    let rows = b.ended(&reply["id"], &[(HOOK, "here"), (SKILL, "main")]).await;
    assert!(rows.iter().all(|row| row["state"] == "done"), "{rows:?}");
    assert_eq!((a.skill().as_deref(), b.skill().as_deref()), (Some("da principal"), Some("da principal")));
    assert!(a.hooked());
}

#[tokio::test]
async fn what_changed_here_after_the_person_saw_it_is_neither_sent_nor_replaced_nor_erased() {
    for (before, picks) in [(Some("vista"), &["delete", "main", "here"][..]), (None, &["main"][..])] {
        let (a, b) = pair().await;
        a.teach("da principal");
        if let Some(text) = before {
            b.teach(text);
        }
        b.round().await;
        let shown = difference(&b.view().await, SKILL).unwrap();
        let version = &shown["version"];
        assert_eq!(version.is_null(), before.is_none());
        b.teach("editada depois");
        for keep in picks {
            // Quem não tinha a entrada não manda versão.
            let mut entry = json!({"entry": SKILL, "keep": keep, "missing": before.is_none(), "main_version": shown["main_version"]});
            if !version.is_null() {
                entry["version"] = version.clone();
            }
            let (status, reply) = b.ask(Method::POST, SYNC, Some(json!({"entries": [entry], "batch": BATCH}))).await;
            assert_eq!(status, 200, "{reply}");
            let row = b.ended(&reply["id"], &[(SKILL, *keep)]).await.remove(0);
            assert_eq!((&row["state"], &row["code"]), (&json!("failed"), &json!("config_sync_item_changed")), "{keep}");
            b.round().await;
            assert_eq!((a.skill().as_deref(), b.skill().as_deref()), (Some("da principal"), Some("editada depois")), "{keep}");
        }
        assert_eq!((&a.view().await["batches"], &b.view().await["batches"]), (&json!([]), &json!([])));
    }
}

#[tokio::test]
async fn what_changed_in_the_main_machine_after_the_person_saw_it_is_neither_kept_nor_replaced_nor_erased() {
    for (before, picks) in [(Some("vista"), &["delete", "main", "here"][..]), (None, &["here"][..])] {
        let (a, b) = pair().await;
        b.teach("de b");
        if let Some(text) = before {
            a.teach(text);
        }
        b.round().await;
        let shown = difference(&b.view().await, SKILL).unwrap();
        assert_eq!(shown["main_version"].is_null(), before.is_none());
        a.teach("editada depois");
        // A comparação já viu a versão nova quando o pedido chega; quem decidiu, não.
        b.round().await;
        for keep in picks {
            // A versão que a principal não tinha não vai no pedido.
            let mut entry = json!({"entry": SKILL, "keep": keep, "version": shown["version"]});
            if before.is_some() {
                entry["main_version"] = shown["main_version"].clone();
            }
            let (status, reply) = b.ask(Method::POST, SYNC, Some(json!({"entries": [entry], "batch": BATCH}))).await;
            assert_eq!(status, 200, "{reply}");
            let row = b.ended(&reply["id"], &[(SKILL, *keep)]).await.remove(0);
            assert_eq!((&row["state"], &row["code"]), (&json!("failed"), &json!("config_sync_item_changed")), "{keep}");
            b.round().await;
            assert_eq!((a.skill().as_deref(), b.skill().as_deref()), (Some("editada depois"), Some("de b")), "{keep}");
        }
        assert_eq!((&a.view().await["batches"], &b.view().await["batches"]), (&json!([]), &json!([])));
    }
}

#[tokio::test]
async fn a_main_machine_that_cannot_undo_is_asked_to_update_before_anything_is_written() {
    let (a, b) = pair().await;
    // Uma principal anterior responde o mesmo, sem dizer que sabe desfazer.
    let older = |path: &str, reply: Vec<u8>| {
        if path != "/api/main-machine/entries" {
            return reply;
        }
        let mut reply: Value = serde_json::from_slice(&reply).unwrap();
        reply.as_object_mut().unwrap().remove("undo");
        reply.to_string().into_bytes()
    };
    let (address, _between) = between(a.address, |_| true, older).await;
    b.knows(&[("a", address)]);
    b.teach("1");
    b.round().await;
    let row = b.finish(SYNC, Some(BATCH), &[(SKILL, "here")]).await.remove(0);
    assert_eq!((&row["state"], &row["code"]), (&json!("failed"), &json!("main_machine_outdated")));
    assert_eq!((a.skill(), &b.view().await["batches"]), (None, &json!([])));
    // Ela foi atualizada, e nada mais mudou nela.
    b.knows(&[("a", a.address)]);
    b.round().await;
    b.confirm(SYNC, &[(SKILL, "here")]).await;
    assert_eq!(a.skill().as_deref(), Some("1"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_hook_goes_without_the_script_when_the_round_does_not_reach_the_main_machine() {
    let (a, b) = pair().await;
    a.teach("da principal");
    b.hook();
    b.round().await;
    let (address, _between) = through(a.address, |path| path != "/api/main-machine/entries").await;
    b.knows(&[("a", address)]);
    b.send_all(&[(HOOK, "here"), (SKILL, "main")]).await;
    let sent = async {
        while b.progress(HOOK).await == "sending" {
            b.round().await;
        }
    };
    tokio::time::timeout(LIMIT, sent).await.expect("o hook ficou esperando");
    assert_eq!((b.progress(HOOK).await, b.progress(SKILL).await), (json!("done"), json!("sending")));
    assert!(a.hooked());
}

#[cfg(unix)]
#[tokio::test]
async fn a_hook_does_not_wait_for_what_brings_no_script() {
    let (a, b) = pair().await;
    std::fs::write(a.path(".claude/settings.json"), json!({"env": {"COR": "azul"}}).to_string()).unwrap();
    a.st.main_machine.remeasure();
    b.hook();
    b.round().await;
    let mut changes = b.st.main_machine.changes();
    b.send_all(&[("claude_env/COR", "main"), (HOOK, "here")]).await;
    // Sem rodada nenhuma: a variável fica liberada e não aplicada.
    let sent = async {
        loop {
            changes.borrow_and_update();
            if b.progress(HOOK).await != "sending" {
                break;
            }
            changes.changed().await.unwrap();
        }
    };
    tokio::time::timeout(LIMIT, sent).await.expect("o hook ficou esperando");
    assert_eq!((b.progress(HOOK).await, b.progress("claude_env/COR").await), (json!("done"), json!("sending")));
}

#[cfg(unix)]
#[tokio::test]
async fn a_hook_refused_by_a_script_enters_when_the_script_arrives_later() {
    let (a, b) = pair().await;
    a.teach("novo");
    a.hook();
    b.teach("velho");
    b.round().await;
    let state = |view: &Value, entry: &str| view["syncs"].as_array().unwrap().iter().find(|row| row["entry"] == entry).unwrap()["state"].clone();
    assert_eq!(a.tap(HOOK, "main").await["state"], "done");
    b.round().await;
    assert_eq!((b.skill().as_deref(), b.hooked(), state(&b.view().await, HOOK)), (Some("velho"), false, json!("failed")));
    assert_eq!(a.tap(SKILL, "main").await["state"], "done");
    b.round().await;
    assert_eq!((b.skill().as_deref(), b.hooked(), state(&b.view().await, HOOK)), (Some("novo"), true, json!("done")));
}

#[cfg(unix)]
#[tokio::test]
async fn a_hook_refused_by_a_script_enters_when_the_script_comes_by_itself() {
    let (a, b) = pair().await;
    for machine in [&a, &b] {
        machine.teach("velho");
    }
    a.hook();
    b.round().await;
    assert_eq!(kinds(&b.view().await), [(HOOK, "only_main")]);
    a.teach("novo");
    assert_eq!(a.tap(HOOK, "main").await["state"], "done");
    b.round().await;
    assert_eq!((b.skill().as_deref(), b.hooked(), kinds(&b.view().await)), (Some("novo"), true, vec![]));
}

#[tokio::test]
async fn what_the_main_machine_creates_and_edits_goes_by_itself_and_an_edit_here_is_asked() {
    let (a, b, c) = three().await;
    for machine in [&b, &c] {
        machine.round().await;
    }
    for text in ["1", "2"] {
        a.teach(text);
        for machine in [&b, &c] {
            machine.round().await;
            assert_eq!((machine.skill().as_deref(), kinds(&machine.view().await)), (Some(text), vec![]));
        }
    }
    assert!(found(&b.path(BACKUPS), "1"), "a versão que saiu fica guardada");
    b.teach("daqui");
    for text in ["2", "3"] {
        a.teach(text);
        b.round().await;
        assert_eq!((b.skill().as_deref(), kinds(&b.view().await)), (Some("daqui"), vec![(SKILL, "changed")]));
    }
    std::fs::remove_dir_all(a.path(".claude/skills/x")).unwrap();
    a.st.main_machine.remeasure();
    c.round().await;
    assert_eq!((c.skill().as_deref(), kinds(&c.view().await)), (Some("2"), vec![(SKILL, "gone_main")]), "apagar pergunta");
}

#[tokio::test]
async fn a_local_address_or_an_older_main_machine_asks_first() {
    let (a, b) = pair().await;
    b.round().await;
    a.settings(json!({"env": {"PROXY": "http://127.0.0.1:8080", "COR": "azul"}}));
    b.round().await;
    assert_eq!((b.setting("/env/COR"), b.setting("/env/PROXY")), (Some(json!("azul")), None));
    assert_eq!(kinds(&b.view().await), [("claude_env/PROXY", "only_main")]);
    b.settings(json!({"env": {"COR": "azul", "PROXY": "http://127.0.0.1:8080"}}));
    b.round().await;
    a.settings(json!({"env": {"PROXY": "https://x.example", "COR": "azul"}}));
    b.round().await;
    assert_eq!(b.setting("/env/PROXY"), Some(json!("http://127.0.0.1:8080")), "o endereço local daqui também não sai sozinho");
    a.settings(json!({"env": {"PROXY": "http://127.0.0.1:8080", "COR": "azul"}}));
    b.round().await;
    // Uma principal anterior não diz o que mudou nas skills dela.
    let older = |path: &str, reply: Vec<u8>| {
        if path != "/api/main-machine/entries" {
            return reply;
        }
        let mut entries: Value = serde_json::from_slice(&reply).unwrap();
        entries.as_object_mut().unwrap().remove("led_trail");
        serde_json::to_vec(&entries).unwrap()
    };
    let (address, _between) = between(a.address, |_| true, older).await;
    b.knows(&[("a", address)]);
    a.teach("1");
    b.round().await;
    assert_eq!(kinds(&b.view().await), [(SKILL, "only_main")]);
}

#[tokio::test]
async fn an_edit_during_the_sending_goes_right_after_it() {
    let (a, b) = pair().await;
    b.round().await;
    a.teach("1");
    let (skill, first) = (a.path(".claude/skills/x/SKILL.md"), Arc::new(std::sync::atomic::AtomicBool::new(true)));
    // A principal só confere as skills de tempos em tempos, e ninguém a avisa desta edição.
    let (address, _between) = through(a.address, move |path| {
        if path == "/api/config-sync/bundle" && first.swap(false, Ordering::SeqCst) {
            std::fs::write(&skill, "2").unwrap();
        }
        true
    })
    .await;
    b.knows(&[("a", address)]);
    b.round().await;
    b.round().await;
    assert_eq!((b.skill().as_deref(), kinds(&b.view().await)), (Some("2"), vec![]));
}

#[cfg(unix)]
#[tokio::test]
async fn a_new_hook_of_the_main_machine_that_does_not_fit_here_becomes_a_question() {
    let (a, b) = pair().await;
    for machine in [&a, &b] {
        machine.teach("1");
    }
    b.round().await;
    b.teach("daqui");
    a.hook();
    b.round().await;
    b.round().await;
    assert_eq!((b.skill().as_deref(), b.hooked()), (Some("daqui"), false));
    assert_eq!(kinds(&b.view().await), [(HOOK, "only_main"), (SKILL, "changed")]);
    assert_eq!(b.tap(SKILL, "main").await["state"], "done");
    assert_eq!(b.tap(HOOK, "main").await["state"], "done");
    assert!(b.hooked());
}

#[cfg(unix)]
#[tokio::test]
async fn the_version_does_not_depend_on_the_exec_permission() {
    use std::os::unix::fs::PermissionsExt;
    let (_a, b) = pair().await;
    let mut versions = Vec::new();
    for mode in [0o644, 0o755] {
        b.teach("igual");
        std::fs::set_permissions(b.path(".claude/skills/x/SKILL.md"), std::fs::Permissions::from_mode(mode)).unwrap();
        b.round().await;
        versions.push(difference(&b.view().await, SKILL).unwrap()["version"].clone());
    }
    assert!(versions[0].is_string());
    assert_eq!(versions[0], versions[1]);
}

#[tokio::test]
async fn a_manual_copy_ends_the_difference_at_once() {
    let (a, b) = pair().await;
    b.teach("1");
    b.round().await;
    assert!(difference(&b.view().await, SKILL).is_some());
    let at = |machine: &Machine, path: &str| format!("http://{}{path}", machine.address);
    let client = reqwest::Client::new();
    let sent = client.get(at(&b, "/api/config-sync/bundle?items=claude_skills")).bearer_auth("fixture-owner").send().await.unwrap();
    let bundle = sent.bytes().await.unwrap();
    let copied = client.post(at(&a, "/api/config-sync/apply?items=claude_skills")).bearer_auth("fixture-owner").body(bundle).send().await.unwrap();
    assert_eq!(copied.status(), 200);
    copied.bytes().await.unwrap();
    assert_eq!(a.skill().as_deref(), Some("1"));
    b.round().await;
    assert_eq!(difference(&b.view().await, SKILL), None);
}

#[tokio::test]
async fn an_undone_copy_leaves_every_machine_as_it_was_also_the_ones_that_were_off() {
    let (a, b, c) = three().await;
    b.teach("1");
    b.round().await;
    // C nunca falou com a principal: a confirmação também vale para quem chega depois.
    b.confirm(COPY, &[(SKILL, "here")]).await;
    c.round().await;
    assert_eq!((a.skill().as_deref(), c.skill().as_deref()), (Some("1"), Some("1")));
    assert_eq!(a.view().await["can_undo"], true);
    for machine in [&a, &b, &c] {
        assert_eq!(machine.batch().await, ("applied".to_owned(), vec![]));
    }
    c.knows(&[("a", crate::refused_address())]);
    a.undo().await;
    assert_eq!((a.skill(), a.batch().await), (None, ("undone".to_owned(), vec![])));
    b.round().await;
    c.round().await;
    assert_eq!((b.skill().as_deref(), c.skill().as_deref()), (Some("1"), Some("1")), "a que está desligada ainda não sabe");
    assert_eq!(kinds(&b.view().await), [(SKILL, "only_here")], "volta a ser a mesma pergunta");
    c.knows(&[("a", a.address)]);
    c.round().await;
    assert_eq!((c.skill(), c.batch().await), (None, ("undone".to_owned(), vec![])));
    assert!(kinds(&c.view().await).is_empty());
    // Pedir de novo não faz mais nada.
    a.undo().await;
    b.round().await;
    assert_eq!((a.skill(), b.skill().as_deref()), (None, Some("1")));
}

#[tokio::test]
async fn who_already_had_the_copied_version_sees_the_same_difference_after_the_undo() {
    let (a, b, c) = three().await;
    for machine in [&b, &c] {
        machine.teach("1");
        machine.round().await;
    }
    b.confirm(COPY, &[(SKILL, "here")]).await;
    c.round().await;
    assert!(kinds(&c.view().await).is_empty());
    a.undo().await;
    for machine in [&b, &c] {
        machine.round().await;
        assert_eq!((machine.skill().as_deref(), kinds(&machine.view().await)), (Some("1"), vec![(SKILL, "only_here")]));
    }
}

#[tokio::test]
async fn the_main_machine_lists_a_batch_that_wrote_only_on_the_others() {
    for (path, before) in [(COPY, None), (SYNC, Some("de b"))] {
        let (a, b) = pair().await;
        a.teach("da principal");
        if let Some(text) = before {
            b.teach(text);
        }
        b.round().await;
        b.confirm(path, &[(SKILL, "main")]).await;
        assert_eq!(b.skill().as_deref(), Some("da principal"));
        assert_eq!(a.batch().await, ("applied".to_owned(), vec![]), "é por ela que se desfaz");
        a.undo().await;
        assert_eq!((a.skill().as_deref(), a.batch().await.0), (Some("da principal"), "undone".to_owned()));
        b.round().await;
        assert_eq!(b.skill().as_deref(), before);
        let kind = if before.is_some() { "changed" } else { "only_main" };
        assert_eq!(kinds(&b.view().await), [(SKILL, kind)]);
        assert_eq!(b.view().await["conflicts"], json!([]));
    }
}

/// A gravação leva os arquivos que viajam; o resto da pasta só volta se ela voltar inteira.
#[cfg(unix)]
#[tokio::test]
async fn a_replaced_or_erased_folder_returns_whole_with_its_links_and_its_repository() {
    for (main, keep) in [(Some("da principal"), "main"), (None, "delete")] {
        let (a, b) = pair().await;
        b.teach("de b");
        let skill = b.path(".claude/skills/x");
        std::fs::create_dir_all(skill.join(".git")).unwrap();
        std::fs::write(skill.join(".git/HEAD"), "ref: main").unwrap();
        std::fs::write(b.path("alvo.md"), "fora da pasta").unwrap();
        std::os::unix::fs::symlink(b.path("alvo.md"), skill.join("link.md")).unwrap();
        if let Some(text) = main {
            a.teach(text);
        }
        b.round().await;
        b.confirm(SYNC, &[(SKILL, keep)]).await;
        assert_eq!(b.skill().as_deref(), main);
        assert!(!skill.join("link.md").exists());
        a.undo().await;
        b.round().await;
        assert_eq!((b.skill().as_deref(), b.batch().await), (Some("de b"), ("undone".to_owned(), vec![])), "{keep}");
        assert_eq!(std::fs::read_to_string(skill.join(".git/HEAD")).unwrap(), "ref: main");
        assert_eq!(std::fs::read_link(skill.join("link.md")).unwrap(), b.path("alvo.md"));
        assert_eq!(std::fs::read_to_string(b.path("alvo.md")).unwrap(), "fora da pasta");
        assert_eq!(a.skill().as_deref(), main);
    }
}

#[tokio::test]
async fn a_loose_value_returns_and_erasing_it_reaches_only_the_accounts_that_have_it() {
    let (a, b) = pair().await;
    let accounts = [("igual", "azul"), ("propria", "verde")];
    for (name, color) in accounts {
        std::fs::create_dir_all(b.path(&format!(".claude-{name}"))).unwrap();
        std::fs::write(b.path(&format!(".claude-{name}/.hangar-conta")), "").unwrap();
        std::fs::write(b.path(&format!(".claude-{name}/settings.json")), json!({"env": {"COR": color}}).to_string()).unwrap();
    }
    let account = |name: &str| -> Value { serde_json::from_slice(&std::fs::read(b.path(&format!(".claude-{name}/settings.json"))).unwrap()).unwrap() };
    b.settings(json!({"env": {"COR": "azul"}, "model": "opus"}));
    a.settings(json!({"model": "sonnet"}));
    b.round().await;
    b.confirm(SYNC, &[("claude_env/COR", "delete"), ("claude_settings/model", "here")]).await;
    assert_eq!((b.setting("/env/COR"), a.setting("/model")), (None, Some(json!("opus"))));
    assert_eq!((account("igual"), account("propria")), (json!({"env": {}}), json!({"env": {"COR": "verde"}})));
    a.undo().await;
    b.round().await;
    assert_eq!((b.setting("/env/COR"), a.setting("/model"), a.setting("/env/COR")), (Some(json!("azul")), Some(json!("sonnet")), None));
    assert_eq!(kinds(&b.view().await), [("claude_env/COR", "only_here"), ("claude_settings/model", "changed")]);
}

#[tokio::test]
async fn a_batch_erases_only_the_version_the_person_saw() {
    let (a, b, c) = three().await;
    b.teach("vista");
    c.teach("outra");
    b.round().await;
    c.round().await;
    b.confirm(SYNC, &[(SKILL, "delete")]).await;
    c.round().await;
    assert_eq!((a.skill(), b.skill(), c.skill().as_deref()), (None, None, Some("outra")));
    assert_eq!(kinds(&c.view().await), [(SKILL, "only_here")]);
}

#[tokio::test]
async fn what_changed_after_the_batch_is_not_touched_and_is_listed() {
    let (a, b, c) = three().await;
    b.teach("1");
    b.edit("1");
    b.round().await;
    c.round().await;
    b.confirm(COPY, &[(SKILL, "here"), (RULE, "here")]).await;
    c.round().await;
    assert_eq!((c.skill().as_deref(), c.text().as_deref()), (Some("1"), Some("1")));
    c.teach("editada");
    c.edit("editada");
    // A regra viaja sozinha: a principal também passa a ter algo que não é do lote.
    c.round().await;
    assert_eq!((a.skill().as_deref(), a.text().as_deref()), (Some("1"), Some("editada")));
    let changed = |entry: &str| (entry.to_owned(), "config_sync_item_changed".to_owned());
    a.undo().await;
    assert_eq!((a.skill(), a.text().as_deref()), (None, Some("editada")));
    assert_eq!(a.batch().await, ("partial".to_owned(), vec![changed(RULE)]));
    c.round().await;
    b.round().await;
    assert_eq!((c.skill().as_deref(), c.text().as_deref()), (Some("editada"), Some("editada")));
    let (state, mut failures) = c.batch().await;
    failures.sort();
    assert_eq!((state.as_str(), failures), ("partial", vec![changed(RULE), changed(SKILL)]));
    assert_eq!((b.skill().as_deref(), b.text().as_deref()), (Some("1"), Some("1")), "quem mandou não perde a versão dela");
}

#[tokio::test]
async fn the_others_wait_while_the_main_machine_gives_back_and_a_restart_in_the_middle_goes_on() {
    let (a, b) = pair().await;
    a.teach("da principal");
    b.teach("de b");
    b.round().await;
    b.confirm(SYNC, &[(SKILL, "here")]).await;
    assert_eq!(a.skill().as_deref(), Some("de b"));
    let entries = async |revision: &str| a.ask(Method::GET, &format!("/api/main-machine/entries?undo=1&machine=b&revision={revision}"), None).await;
    let before = entries("").await.1;
    assert_eq!(before["released"][SKILL]["batch"], BATCH);
    let (status, view) = a.ask(Method::POST, UNDO, Some(json!({"batch": BATCH}))).await;
    assert_eq!((status, &view["batches"][0]["state"]), (200, &json!("undoing")));
    let (status, refused) = entries("").await;
    assert_eq!((status, &refused["detail"]["code"]), (409, &json!("config_sync_busy")));
    // A queda entre tirar o que o lote deixou e devolver o de antes.
    std::fs::remove_dir_all(a.path(".claude/skills/x")).unwrap();
    hangar_main_machine::edit_batch(a.home.path(), BATCH, |batch| batch.record_mut(SKILL).unwrap().content.as_mut().unwrap().restoring = true).unwrap().unwrap();
    a.st.main_machine.remeasure();
    a.round().await;
    assert_eq!((a.skill().as_deref(), a.batch().await), (Some("da principal"), ("undone".to_owned(), vec![])));
    let after = entries("").await.1;
    assert_eq!((&after["undone"], &after["released"]), (&json!([BATCH]), &json!({})));
    assert_ne!(after["revision"], before["revision"], "quem guardou a resposta de antes pergunta de novo");
    let same = entries(&after["revision"].as_str().unwrap().replace(':', "%3A")).await.1;
    assert_eq!((&same["same"], &same["undone"]), (&json!(true), &json!([BATCH])));
    b.round().await;
    assert_eq!((b.skill().as_deref(), kinds(&b.view().await)), (Some("de b"), vec![(SKILL, "changed")]));
}

#[tokio::test]
async fn a_machine_that_cannot_undo_does_not_receive_the_skill_of_a_batch() {
    for path in [SYNC, COPY] {
        let (a, b) = pair().await;
        b.teach("1");
        b.round().await;
        b.confirm(path, &[(SKILL, "here")]).await;
        let released = async |undo: &str| a.ask(Method::GET, &format!("/api/main-machine/entries?machine=b&revision={undo}"), None).await.1["released"].clone();
        assert_eq!(released("").await, json!({}), "{path}");
        assert_eq!(released("&undo=1").await[SKILL]["batch"], BATCH, "{path}");
    }
}

#[tokio::test]
async fn a_copy_of_a_batch_does_not_replace_the_edited_rule_of_a_machine_that_cannot_undo() {
    use hangar_main_machine::{MainView, Release, Side, Sides, State, plan};
    let (a, b) = pair().await;
    a.edit("0");
    b.round().await;
    std::fs::remove_file(a.path(".claude/rules/a.md")).unwrap();
    b.round().await;
    b.confirm(COPY, &[(RULE, "here")]).await;
    let sent = a.ask(Method::GET, "/api/main-machine/entries?machine=c&revision=", None).await.1;
    let there: Sides = serde_json::from_value(sent["snapshot"]["sides"].clone()).unwrap();
    let released: std::collections::BTreeMap<String, Release> = serde_json::from_value(sent["released"].clone()).unwrap();
    // A máquina que estava desligada: acertada com a versão de antes da remoção, e com a regra editada desde então.
    let mut state = State::default();
    state.agree(RULE, "h0".into(), "h0".into());
    let here = Sides::from([(RULE.to_owned(), Side::Present("h2".into()))]);
    let replaced = |released: &std::collections::BTreeMap<String, Release>| {
        plan(&here, &MainView { sides: &there, released }, &state).conflicts.iter().any(|entry| entry == RULE)
    };
    assert!(replaced(&Default::default()), "sem a liberação, a daqui daria lugar à da principal");
    assert!(!replaced(&released));
}

#[tokio::test]
async fn an_order_of_an_undone_batch_is_refused_on_both_sides() {
    let (a, b) = pair().await;
    b.teach("1");
    b.settings(json!({"env": {"COR": "azul"}}));
    b.round().await;
    b.confirm(COPY, &[(SKILL, "here")]).await;
    a.undo().await;
    let late = [("claude_env/COR", "here")];
    // Antes de B saber, quem recusa é a principal; depois, a própria B.
    for round in [false, true] {
        if round {
            b.round().await;
        }
        let row = b.finish(COPY, Some(BATCH), &late).await.remove(0);
        assert_eq!((&row["state"], &row["code"]), (&json!("failed"), &json!("main_machine_batch_undone")), "já soube: {round}");
        assert_eq!(a.setting("/env/COR"), None);
    }
    let (status, refused) = b.ask(Method::POST, IGNORE, Some(json!({"entries": ["claude_env/COR"], "batch": BATCH}))).await;
    assert_eq!((status, &refused["detail"]["code"]), (409, &json!("main_machine_batch_undone")));
    assert!(difference(&b.view().await, "claude_env/COR").is_some());
}

#[tokio::test]
async fn what_was_left_as_it_is_in_a_batch_is_asked_again_after_the_undo() {
    let (a, b) = pair().await;
    b.teach("1");
    b.settings(json!({"env": {"COR": "azul"}}));
    b.round().await;
    b.confirm(COPY, &[("claude_env/COR", "here")]).await;
    let (status, view) = b.ask(Method::POST, IGNORE, Some(json!({"entries": [SKILL], "batch": BATCH}))).await;
    assert_eq!((status, difference(&view, SKILL)), (200, None));
    a.undo().await;
    b.round().await;
    assert_eq!(kinds(&b.view().await), [("claude_env/COR", "only_here"), (SKILL, "only_here")]);
}

#[tokio::test]
async fn only_the_main_machine_undoes_and_only_what_it_keeps() {
    let (a, b) = pair().await;
    b.teach("1");
    b.round().await;
    b.confirm(COPY, &[(SKILL, "here")]).await;
    let undo = |batch: &str| Some(json!({"batch": batch}));
    for (machine, batch, status, code) in [
        (&b, BATCH, 409, "main_machine_not_main"),
        (&a, "outro", 404, "main_machine_batch_unknown"),
        (&a, "../fora", 422, "main_machine_invalid"),
    ] {
        let (answered, refused) = machine.ask(Method::POST, UNDO, undo(batch)).await;
        assert_eq!((answered, &refused["detail"]["code"]), (status, &json!(code)), "{batch}");
    }
    let bad = json!({"entries": [{"entry": SKILL, "keep": "here"}], "batch": "a b"});
    assert_eq!(b.ask(Method::POST, COPY, Some(bad)).await.0, 422);
    assert_eq!(a.skill().as_deref(), Some("1"));
}

#[tokio::test]
async fn another_main_machine_ends_the_batches() {
    let (a, b, c) = three().await;
    b.teach("1");
    b.round().await;
    b.confirm(COPY, &[(SKILL, "here")]).await;
    c.round().await;
    b.choose("b", &[]).await;
    for machine in [&b, &a, &c] {
        machine.round().await;
        assert_eq!(machine.view().await["batches"], json!([]));
    }
    assert_eq!(b.ask(Method::POST, UNDO, Some(json!({"batch": BATCH}))).await.0, 404);
    assert_eq!((a.skill().as_deref(), c.skill().as_deref()), (Some("1"), Some("1")));
}

#[tokio::test]
async fn what_the_machine_no_longer_keeps_is_listed_as_expired() {
    let (a, b) = pair().await;
    a.teach("da principal");
    b.round().await;
    b.confirm(COPY, &[(SKILL, "main")]).await;
    hangar_main_machine::edit_batch(b.home.path(), BATCH, |batch| batch.expired = true).unwrap().unwrap();
    assert_eq!(b.view().await["batches"], json!([]), "o vencido não se oferece");
    a.undo().await;
    b.round().await;
    assert_eq!(b.batch().await, ("partial".to_owned(), vec![(SKILL.to_owned(), "main_machine_undo_expired".to_owned())]));
    assert_eq!(b.skill().as_deref(), Some("da principal"));
}

#[cfg(unix)]
#[tokio::test]
async fn the_script_that_came_with_a_hook_leaves_with_it() {
    let (a, b) = pair().await;
    std::fs::create_dir_all(b.path("bin")).unwrap();
    std::fs::write(b.path("bin/gate.sh"), "#!/bin/sh\n# Confere o que vai sair.\n").unwrap();
    let command = b.path("bin/gate.sh").display().to_string();
    b.settings(json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": command}]}]}}));
    b.round().await;
    assert_eq!(difference(&b.view().await, HOOK).unwrap()["about"], "Confere o que vai sair.");
    b.confirm(COPY, &[(HOOK, "here")]).await;
    let uses = |machine: &Machine| std::fs::read_to_string(machine.path(".claude/settings.json")).is_ok_and(|text| text.contains("gate.sh"));
    assert!(a.path("bin/gate.sh").exists() && uses(&a));
    a.undo().await;
    b.round().await;
    assert_eq!(a.batch().await, ("undone".to_owned(), vec![]));
    assert!(!a.path("bin/gate.sh").exists() && !uses(&a));
    assert!(b.path("bin/gate.sh").exists() && uses(&b));
}

/// O atalho para um arquivo do Hangar não aparece no retrato, e a gravação o troca do mesmo jeito.
#[cfg(unix)]
#[tokio::test]
async fn a_link_that_is_not_compared_and_the_batch_replaced_returns() {
    let (a, b) = pair().await;
    let entry = "claude_hooks/hooks/x.sh";
    let (own, link) = (b.path(".hangar/current/x.sh"), b.path(".claude/hooks/x.sh"));
    for folder in [a.path(".claude/hooks"), b.path(".claude/hooks"), b.path(".hangar/current")] {
        std::fs::create_dir_all(folder).unwrap();
    }
    std::fs::write(a.path(".claude/hooks/x.sh"), "da pessoa").unwrap();
    std::fs::write(&own, "do hangar").unwrap();
    std::os::unix::fs::symlink(&own, &link).unwrap();
    a.st.main_machine.remeasure();
    b.st.main_machine.remeasure();
    b.round().await;
    assert_eq!(kinds(&b.view().await), [(entry, "only_main")]);
    b.confirm(COPY, &[(entry, "main")]).await;
    assert!(!link.is_symlink() && std::fs::read_to_string(&link).unwrap() == "da pessoa");
    a.undo().await;
    b.round().await;
    assert_eq!(b.batch().await, ("undone".to_owned(), vec![]));
    assert_eq!((std::fs::read_link(&link).unwrap(), std::fs::read_to_string(&own).unwrap()), (own.clone(), "do hangar".to_owned()));
}

#[tokio::test]
async fn what_failed_by_chance_is_tried_some_rounds_and_again_when_the_person_asks_again() {
    let (a, b, c) = three().await;
    a.teach("de a");
    b.teach("de b");
    c.teach("de c");
    b.round().await;
    c.round().await;
    b.confirm(SYNC, &[(SKILL, "here")]).await;
    c.round().await;
    assert_eq!((a.skill().as_deref(), c.skill().as_deref()), (Some("de b"), Some("de b")));
    // A cópia de antes fica fora do alcance por um tempo.
    for machine in [&a, &c] {
        std::fs::rename(machine.path(BACKUPS), machine.path("longe")).unwrap();
    }
    assert_eq!(a.ask(Method::POST, UNDO, Some(json!({"batch": BATCH}))).await.0, 200);
    assert!(sync(&a.st).await, "ainda vai tentar de novo");
    assert_eq!(a.batch().await, ("undoing".to_owned(), vec![]));
    a.round().await;
    b.round().await;
    c.round().await;
    let missing = || ("partial".to_owned(), vec![(SKILL.to_owned(), "config_sync_entry_missing".to_owned())]);
    assert_eq!((a.batch().await, c.batch().await), (missing(), missing()));
    for machine in [&a, &c] {
        std::fs::rename(machine.path("longe"), machine.path(BACKUPS)).unwrap();
    }
    a.undo().await;
    b.round().await;
    c.round().await;
    for (machine, text) in [(&a, "de a"), (&b, "de b"), (&c, "de c")] {
        assert_eq!((machine.skill().as_deref(), machine.batch().await), (Some(text), ("undone".to_owned(), vec![])));
    }
}

#[tokio::test]
async fn the_account_that_already_had_the_server_keeps_it_after_the_undo() {
    let (a, b) = pair().await;
    let server = json!({"mcpServers": {"x": {"command": "sh"}}});
    for (name, servers) in [("dona", server.clone()), ("espelho", json!({"mcpServers": {}}))] {
        std::fs::create_dir_all(a.path(&format!(".claude-{name}"))).unwrap();
        std::fs::write(a.path(&format!(".claude-{name}/.hangar-conta")), "").unwrap();
        std::fs::write(a.path(&format!(".claude-{name}/.claude.json")), servers.to_string()).unwrap();
    }
    std::fs::write(b.path(".claude.json"), server.to_string()).unwrap();
    b.st.main_machine.remeasure();
    b.round().await;
    b.confirm(COPY, &[("claude_mcp/x", "here")]).await;
    let has = |path: &str| {
        let raw = std::fs::read(a.path(path)).unwrap();
        serde_json::from_slice::<Value>(&raw).unwrap().pointer("/mcpServers/x").is_some()
    };
    assert!(has(".claude.json"));
    // A sessão seguinte da conta copia do principal.
    std::fs::copy(a.path(".claude.json"), a.path(".claude-espelho/.claude.json")).unwrap();
    a.undo().await;
    assert_eq!(a.batch().await, ("undone".to_owned(), vec![]));
    assert_eq!((has(".claude.json"), has(".claude-dona/.claude.json"), has(".claude-espelho/.claude.json")), (false, true, false));
}

/// As linhas do andamento, em ordem de entrada.
fn syncs(view: &Value) -> Vec<(String, String, String)> {
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    view["syncs"].as_array().unwrap().iter().map(|row| (text(&row["entry"]), text(&row["name"]), text(&row["state"]))).collect()
}

#[tokio::test]
async fn what_is_still_to_be_applied_is_shown_as_on_its_way() {
    const OTHER: &str = "claude_skills/skills/y";
    let row = |entry: &str, name: &str, state: &str| (entry.to_owned(), name.to_owned(), state.to_owned());
    for undone in [false, true] {
        let (a, b) = pair().await;
        a.teach("1");
        std::fs::create_dir_all(a.path(".claude/skills/y")).unwrap();
        std::fs::write(a.path(".claude/skills/y/SKILL.md"), "1").unwrap();
        a.st.main_machine.remeasure();
        b.round().await;
        a.confirm(COPY, &[(SKILL, "main"), (OTHER, "main")]).await;
        // A rodada para na primeira: a segunda ainda não teve a vez dela.
        let (address, _between) = through(a.address, |path| path != "/api/config-sync/bundle").await;
        b.knows(&[("a", address)]);
        b.round().await;
        let view = b.view().await;
        assert_eq!((b.skill(), kinds(&view)), (None, vec![]));
        assert_eq!(syncs(&view), [row(SKILL, "x", "sending"), row(OTHER, "y", "sending")]);
        if undone {
            a.undo().await;
        } else {
            b.knows(&[("a", a.address)]);
        }
        b.round().await;
        let left = if undone { vec![] } else { vec![row(SKILL, "x", "done"), row(OTHER, "y", "done")] };
        assert_eq!(syncs(&b.view().await), left, "desfeito antes de chegar: {undone}");
        assert_eq!(b.skill().is_some(), !undone);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn what_failed_is_not_shown_again_as_on_its_way_while_the_rest_waits() {
    let (a, b) = pair().await;
    a.teach("novo");
    a.hook();
    let hooks = a.setting("/hooks").unwrap();
    a.settings(json!({"hooks": hooks, "model": "opus"}));
    b.teach("velho");
    b.round().await;
    a.confirm(SYNC, &[(HOOK, "main"), ("claude_settings/model", "main")]).await;
    let asked = Arc::new(std::sync::atomic::AtomicU32::new(0));
    // O hook chega e é recusado pelo script daqui; o ajuste, que vem depois, não chega.
    let (address, _between) = through(a.address, move |path| path != "/api/config-sync/bundle" || asked.fetch_add(1, Ordering::SeqCst) == 0).await;
    b.knows(&[("a", address)]);
    b.round().await;
    let row = |entry: &str, name: &str, state: &str| (entry.to_owned(), name.to_owned(), state.to_owned());
    assert_eq!(syncs(&b.view().await), [row(HOOK, "Stop", "failed"), row("claude_settings/model", "model", "sending")]);
}

#[tokio::test]
async fn an_empty_list_after_a_restart_says_that_nothing_was_compared_yet() {
    let alone = Machine::new("sem escolha").await;
    assert_eq!(alone.view().await["compared"], true);
    let (a, b) = pair().await;
    b.teach("1");
    assert_eq!((&a.view().await["compared"], &b.view().await["compared"]), (&json!(true), &json!(false)));
    b.round().await;
    assert_eq!(b.view().await["compared"], true);
    let b = b.restarted("b").await;
    b.knows(&[("a", crate::refused_address())]);
    // Sem alcançar a principal, a rodada não compara nada.
    b.round().await;
    let view = b.view().await;
    assert_eq!((&view["role"], &view["compared"], kinds(&view)), (&json!("follower"), &json!(false), vec![]));
    b.knows(&[("a", a.address)]);
    b.round().await;
    let view = b.view().await;
    assert_eq!((&view["compared"], kinds(&view)), (&json!(true), vec![(SKILL, "only_here")]));
    b.knows(&[("a", crate::refused_address())]);
    b.round().await;
    assert_eq!(b.view().await["compared"], true, "a principal fora do ar não apaga o que já se comparou");
    b.knows(&[("a", a.address)]);
    a.knows(&[("b", b.address)]);
    a.choose("a", &["b"]).await;
    b.round().await;
    let view = b.view().await;
    assert_eq!((&view["role"], &view["compared"]), (&json!("apart"), &json!(true)));
}

/// Com os ciclos de verdade: a principal acorda a outra, que traz sem esperar a volta.
#[tokio::test]
async fn the_main_machine_wakes_the_other_when_something_changes() {
    let (a, b) = pair().await;
    let mut changes = b.st.main_machine.changes();
    let _running = [&a, &b].map(|machine| Running(spawn(machine.st.clone())));
    // A primeira ainda pode chegar pela rodada da partida.
    for text in ["1", "2", "3"] {
        a.edit(text);
        a.st.main_machine.wake();
        tokio::time::timeout(LIMIT, async {
            while b.text().as_deref() != Some(text) {
                changes.changed().await.unwrap();
            }
        })
        .await
        .expect("a mudança não chegou");
    }
}
