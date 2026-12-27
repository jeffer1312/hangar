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
    async fn send_all(&self, picks: &[(&str, &str)]) -> Value {
        let entries: Vec<Value> = picks.iter().map(|(entry, keep)| json!({"entry": entry, "keep": keep})).collect();
        let (status, reply) = self.ask(Method::POST, SYNC, Some(json!({"entries": entries}))).await;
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
        let mut changes = self.st.main_machine.changes();
        let reply = self.send_all(picks).await;
        let finished = async {
            loop {
                changes.borrow_and_update();
                let view = self.view().await;
                let rows: Vec<Value> = view["syncs"].as_array().unwrap().iter().filter(|row| row["id"] == reply["id"]).cloned().collect();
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

/// Um endereço em que ninguém atende.
async fn closed() -> SocketAddr {
    tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap()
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
    let forward = move |request: axum::extract::Request| {
        let before = before.clone();
        async move {
            let (parts, body) = request.into_parts();
            if !before(parts.uri.path()) {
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
            (status, [("content-type", "application/json")], sent.bytes().await.unwrap())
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
    b.knows(&[("a", closed().await)]);
    b.round().await;
    assert_eq!(b.view().await["error"], "main_machine_main_unreachable", "nunca a alcançou");
    b.knows(&[("a", a.address)]);
    a.edit("1");
    b.round().await;
    b.knows(&[("a", closed().await)]);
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
    let off = closed().await;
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
        (Method::POST, "/api/main-machine/differences/ignore"),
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
    assert_eq!(shown, json!({"entry": SKILL, "kind": "only_here", "name": "x", "can_delete": true, "version": version}));
    // O mesmo conteúdo em outra máquina tem a mesma versão, e outro conteúdo, outra.
    for (text, same) in [("1", true), ("2", false)] {
        c.teach(text);
        c.round().await;
        assert_eq!(difference(&c.view().await, SKILL).unwrap()["version"] == version, same);
    }
    std::fs::remove_dir_all(c.path(".claude/skills/x")).unwrap();
    c.st.main_machine.remeasure();
    // A terceira está desligada na hora do toque.
    c.knows(&[("a", closed().await)]);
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
    c.knows(&[("a", closed().await)]);
    assert_eq!(b.copy_missing(SKILL).await["state"], "done");
    c.knows(&[("a", a.address)]);
    c.round().await;
    assert_eq!((a.skill().as_deref(), c.skill().as_deref()), (Some("de b"), Some("de c")));
    let view = c.view().await;
    assert_eq!(difference(&view, SKILL).unwrap()["kind"], "changed", "a pessoa escolhe depois");
    assert_eq!(view["conflicts"], json!([]));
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
    let settings = json!({"model": "opus"}).to_string();
    std::fs::write(a.path(".claude/settings.json"), &settings).unwrap();
    a.st.main_machine.remeasure();
    b.round().await;
    let model = "claude_settings/model";
    assert_eq!(difference(&b.view().await, model).unwrap(), json!({"entry": model, "kind": "only_main", "name": "model", "can_delete": false, "version": null}));
    assert_eq!(b.tap(model, "delete").await["code"], "config_sync_entry_unsupported");
    assert_eq!(b.tap(SKILL, "here").await["code"], "main_machine_no_difference");
    assert_eq!(std::fs::read_to_string(a.path(".claude/settings.json")).unwrap(), settings);
    for entries in [json!([]), json!([{"entry": "claude_accounts/x", "keep": "here"}]), json!([{"entry": SKILL, "keep": "outro"}])] {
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

#[tokio::test]
async fn what_waits_for_a_tap_does_not_spend_the_trail() {
    let (a, b) = pair().await;
    b.round().await;
    let steps = || hangar_main_machine::load_state(a.home.path()).unwrap().trail.len();
    let before = steps();
    for text in ["1", "2", "3"] {
        a.teach(text);
        b.round().await;
    }
    #[cfg(unix)]
    {
        a.hook();
        b.round().await;
    }
    assert_eq!(steps(), before);
    assert_eq!(difference(&b.view().await, SKILL).unwrap()["kind"], "only_main", "e a mudança chega mesmo assim");
    a.edit("1");
    b.round().await;
    assert!(steps() > before);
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
