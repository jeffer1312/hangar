use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hangar_package::Manifest;

use super::*;
use crate::update::dev::tests::{behind_clone, sh};

const VERSION: &str = "0.1.0.5";

const UNIT: &str = "[Unit]\nDescription=hangar backend\n\n[Service]\nWorkingDirectory=CHECKOUT/backend\nEnvironment=MALLOC_ARENA_MAX=2\nExecStart=/usr/bin/uv run python -m app.main\nRestart=on-failure\n\n[Install]\nWantedBy=default.target\n";

/// Para e sobe anotando; `fail_start` faz a primeira subida falhar, `fail_restop` a segunda parada.
#[derive(Default)]
struct FakeService {
    calls: Mutex<Vec<&'static str>>,
    /// A intenção de cada parada, na ordem.
    intents: Mutex<Vec<RestartIntent>>,
    /// Quantas vezes o serviço do front saiu, à parte das paradas e subidas do backend.
    fronts: AtomicUsize,
    /// Quantas vezes a volta devolveu o serviço do front.
    fronts_back: AtomicUsize,
    starts: Arc<AtomicUsize>,
    fail_start: bool,
    fail_restop: bool,
    /// Roda na primeira subida: o que o backend novo mexe antes de a prova falhar.
    on_start: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Avisa a cada subida (o "sinal" chega durante a prova).
    started: tokio::sync::Notify,
}

impl Service for FakeService {
    fn stop(&self, why: RestartIntent) -> Result<(), String> {
        self.intents.lock().unwrap().push(why);
        let mut calls = self.calls.lock().unwrap();
        calls.push("stop");
        if self.fail_restop && calls.iter().filter(|c| **c == "stop").count() == 2 { return Err("systemctl stop saiu com 1".into()); }
        Ok(())
    }
    fn retire_front(&self) -> Result<(), String> {
        self.fronts.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn restore_front(&self) -> Result<(), String> {
        self.fronts_back.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn start(&self) -> Result<(), String> {
        self.calls.lock().unwrap().push("start");
        if let Some(touch) = self.on_start.lock().unwrap().take() { touch(); }
        let n = self.starts.fetch_add(1, Ordering::SeqCst) + 1;
        self.started.notify_one();
        if self.fail_start && n == 1 { return Err("systemctl start saiu com 1".into()); }
        Ok(())
    }
}

/// O pacote "baixado": uma pasta de versão com o manifesto, como o `prepare` deixaria.
#[derive(Default)]
struct FakeFetcher {
    calls: AtomicUsize,
    channels: Mutex<Vec<String>>,
}

impl Fetcher for FakeFetcher {
    fn fetch<'a>(&'a self, layout: &'a Layout, channel: &'a str) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Fetched, String>> + Send + 'a>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.channels.lock().unwrap().push(channel.to_owned());
            let dir = layout.versions().join(VERSION);
            std::fs::create_dir_all(dir.join("backend/hooks")).unwrap();
            std::fs::create_dir_all(dir.join("scripts")).unwrap();
            let manifest = Manifest { version: VERSION.into(), commit: format!("commit-{VERSION}"), channel: "latest".into(), protocol: 7,
                api: 1, os: "test".into(), boot: None, files: BTreeMap::new() };
            std::fs::write(dir.join("manifest.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
            Ok(Fetched::Version { dir, manifest })
        })
    }
}

/// Antes da primeira subida, o servidor de antes (pid 1); depois, o novo (pid 2) com o commit do
/// pacote. `proves = false`: o novo nunca responde.
struct FakeHealth {
    starts: Arc<AtomicUsize>,
    proves: bool,
}

impl HealthProbe for FakeHealth {
    async fn read(&self) -> Reading {
        // Cada subida é um processo novo.
        match self.starts.load(Ordering::SeqCst) {
            0 => Reading::Rust { protocol: 7, pid: Some(1), commit: None },
            n if self.proves => Reading::Rust { protocol: 7, pid: Some(n as u32 + 1), commit: Some(format!("commit-{VERSION}")) },
            _ => Reading::Down("connection refused".into()),
        }
    }
}

/// Uma máquina Linux em teste: home, checkout limpo na `main` com upstream, unit do backend, dados do
/// usuário, hooks do Kimi e do Codex apontando para o checkout e atalhos em `~/.local/bin`.
struct Box_ {
    _dir: tempfile::TempDir,
    home: PathBuf,
    checkout: PathBuf,
    launcher: PathBuf,
}

impl Box_ {
    fn new() -> Box_ {
        let dir = tempfile::tempdir().unwrap();
        let checkout = behind_clone(dir.path());
        let home = dir.path().join("home");
        let backend = checkout.join("backend");
        std::fs::create_dir_all(backend.join("launchers")).unwrap();
        std::fs::create_dir_all(checkout.join("scripts")).unwrap();
        std::fs::write(backend.join(".env"), "CP_AUTH_TOKEN=segredo\nCP_SERVER_ID=caixa\n").unwrap();
        std::fs::write(backend.join("peers.json"), "{\"peers\": []}\n").unwrap();
        std::fs::write(backend.join("launchers/x.sh"), "echo x\n").unwrap();
        std::fs::write(checkout.join("scripts/hangar-send"), "#!/bin/sh\n").unwrap();
        let unit_dir = home.join(".config/systemd/user");
        std::fs::create_dir_all(&unit_dir).unwrap();
        std::fs::write(unit_dir.join("hangar-backend.service"), UNIT.replace("CHECKOUT", &checkout.display().to_string())).unwrap();
        let hooks = backend.join("hooks").display().to_string();
        std::fs::create_dir_all(home.join(".kimi-code")).unwrap();
        std::fs::write(home.join(".kimi-code/config.toml"), format!(
            "default_model = \"k2\"\n\n[providers.x]\napi_key = \"chave\"\n\n# hangar: marcadores de estado + bilhete pane->sessao (app/kimi_hook_installer).\n\
             # Remova este bloco para desligar o rastreio de sessoes Kimi pelo app.\n[[hooks]]\nevent = \"Stop\"\ncommand = '\"/py\" \"{hooks}/kimi_state_hook.py\"'\ntimeout = 5\n\n\
             [[hooks]]\nevent = \"Stop\"\ncommand = 'alheio.sh'\ntimeout = 5\n")).unwrap();
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::fs::write(home.join(".codex/hooks.json"), serde_json::to_vec_pretty(&serde_json::json!({"hooks": {
            "Stop": [{"hooks": [{"type": "command", "command": format!("\"/py\" \"{hooks}/state_hook.py\" || exit 0")}]},
                     {"hooks": [{"type": "command", "command": "alheio.sh"}]}],
        }})).unwrap()).unwrap();
        std::fs::create_dir_all(home.join(".local/bin")).unwrap();
        std::os::unix::fs::symlink(checkout.join("scripts/hangar-send"), home.join(".local/bin/hangar-send")).unwrap();
        std::os::unix::fs::symlink("/usr/bin/true", home.join(".local/bin/alheio")).unwrap();
        std::fs::create_dir_all(home.join(".hangar")).unwrap();
        std::fs::write(home.join(".hangar/backend-dir"), format!("{}\n", backend.display())).unwrap();
        std::fs::write(home.join(".hangar/plugin-dir"), format!("{}/plugins/hangar\n", checkout.display())).unwrap();
        // Como no repositório de verdade, os dados do usuário não aparecem no `git status`.
        std::fs::write(checkout.join(".git/info/exclude"), "backend/\nscripts/\n").unwrap();
        let launcher = dir.path().join("hangar-server-novo");
        std::fs::write(&launcher, "binário").unwrap();
        Box_ { _dir: dir, home, checkout, launcher }
    }

    fn machine<'a>(&self, service: &'a FakeService, fetcher: &'a FakeFetcher) -> Machine<'a> {
        Machine {
            home: self.home.clone(), checkout: self.checkout.clone(), windows: false,
            systemd_dir: self.home.join(".config/systemd/user"), tasks_dir: None,
            kimi_home: self.home.join(".kimi-code"), codex_homes: vec![self.home.join(".codex")],
            launcher_source: self.launcher.clone(), in_service_group: false, state_dir: self.state_dir(), service, fetcher,
            settings: Settings { download_deadline: Duration::from_secs(5), health_deadline: Duration::from_millis(300), health_interval: Duration::from_millis(10) },
        }
    }

    fn unit(&self) -> String { std::fs::read_to_string(self.home.join(".config/systemd/user/hangar-backend.service")).unwrap() }
    fn current(&self) -> PathBuf { self.home.join(".hangar/current") }
    fn state_dir(&self) -> PathBuf { self.home.join(".claude/.hangar-update") }
    fn step_applied(&self) -> bool { crate::update::steps::applied(&self.state_dir()).unwrap().contains(STEP_ID) }
    fn marker(&self) -> Option<serde_json::Value> {
        std::fs::read(self.home.join(".hangar/migration.json")).ok().map(|b| serde_json::from_slice(&b).unwrap())
    }
}

fn health(service: &FakeService, proves: bool) -> FakeHealth { FakeHealth { starts: service.starts.clone(), proves } }

/// A causa de cada parada; toda parada da migração é uma atualização.
fn stop_causes(service: &FakeService) -> Vec<&'static str> {
    let intents = service.intents.lock().unwrap();
    assert!(intents.iter().all(|i| i.kind == hangar_api::status::ExitKind::Update && i.from.is_none() && i.to.is_none()), "{intents:?}");
    intents.iter().map(|i| i.cause).collect()
}

/// Toda a árvore: caminho → alvo do link ou conteúdo.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, String> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            let value = if kind.is_symlink() { format!("-> {}", std::fs::read_link(&path).unwrap().display()) }
                else if kind.is_dir() { stack.push(path.clone()); "dir".into() }
                else { String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned() };
            out.insert(path, value);
        }
    }
    out
}

#[test]
fn migrate_step_id_is_the_step_file() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/atualizacoes").join(format!("{STEP_ID}.md"));
    let (fields, _) = crate::update::steps::frontmatter(&std::fs::read_to_string(&file).unwrap());
    assert_eq!(fields.get("id").map(String::as_str), Some(STEP_ID));
}

#[test]
fn migrate_is_package_unless_the_install_asked_for_developer() {
    let main = Facts { branch: "main".into(), dev_requested: false };
    assert_eq!(decide(&main), (Mode::Package, None));
    assert_eq!(decide(&Facts { branch: "PM-1".into(), ..main.clone() }), (Mode::Package, None), "a branch do checkout não escolhe o modo");
    let (mode, why) = decide(&Facts { dev_requested: true, ..main });
    assert_eq!(mode, Mode::Developer);
    assert!(why.is_some());
}

#[tokio::test]
async fn migrate_clean_checkout_becomes_package() {
    let b = Box_::new();
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    let outcome = migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await.unwrap();
    assert_eq!(outcome, Outcome::Migrated(Mode::Package));
    assert!(b.step_applied(), "o passo que roda a migração fica registrado: a tela não o anuncia de novo");
    assert_eq!(fetcher.calls.load(Ordering::SeqCst), 1);
    assert_eq!(*fetcher.channels.lock().unwrap(), ["latest"]);
    assert_eq!(*service.calls.lock().unwrap(), ["stop", "start"]);
    assert_eq!(stop_causes(&service), ["migrate"]);
    assert_eq!(service.fronts.load(Ordering::SeqCst), 1, "a porta do front passa ao servidor");

    // Dados do usuário no lugar novo, com um link no antigo.
    let config = b.home.join(".hangar/config");
    assert_eq!(std::fs::read_to_string(config.join(".env")).unwrap(), "CP_AUTH_TOKEN=segredo\nCP_SERVER_ID=caixa\n");
    assert_eq!(std::fs::read_link(b.checkout.join("backend/.env")).unwrap(), config.join(".env"));
    assert_eq!(std::fs::read_link(b.checkout.join("backend/peers.json")).unwrap(), config.join("peers.json"));
    assert_eq!(std::fs::read_to_string(b.checkout.join("backend/launchers/x.sh")).unwrap(), "echo x\n", "pelo link");
    assert_eq!(std::fs::read_to_string(config.join("launchers/x.sh")).unwrap(), "echo x\n");
    assert!(!config.join("projects.json").exists(), "o que não existia não nasce");

    assert_eq!(std::fs::canonicalize(b.current()).unwrap(), std::fs::canonicalize(b.home.join(".hangar/versions").join(VERSION)).unwrap());
    let launcher = b.home.join(".hangar/bin/hangar-launcher");
    assert_eq!(std::fs::read_to_string(&launcher).unwrap(), "binário");
    let unit = b.unit();
    assert!(unit.contains(&format!("ExecStart=\"{}\" launch backend\n", launcher.display())), "{unit}");
    assert!(!unit.contains("uv run"), "{unit}");
    assert!(unit.contains("MALLOC_ARENA_MAX=2"), "o resto da unit fica");

    // Uso avulso pelo `current`, nunca pelo checkout.
    assert_eq!(std::fs::read_link(b.home.join(".local/bin/hangar-send")).unwrap(), b.current().join("scripts/hangar-send"));
    assert_eq!(std::fs::read_link(b.home.join(".local/bin/alheio")).unwrap(), Path::new("/usr/bin/true"));
    assert_eq!(std::fs::read_to_string(b.home.join(".hangar/backend-dir")).unwrap(), format!("{}\n", b.current().join("backend").display()));
    assert_eq!(std::fs::read_to_string(b.home.join(".hangar/install-root-dir")).unwrap(), format!("{}\n", b.current().display()));
    assert_eq!(std::fs::read_to_string(b.home.join(".hangar/plugin-dir")).unwrap(), format!("{}\n", b.current().join("plugins/hangar").display()));

    let marker = b.marker().expect("marca");
    assert_eq!(marker["mode"], "package");
    assert_eq!(marker["version"], VERSION);
    assert_eq!(marker["checkout"], b.checkout.display().to_string());
    assert!(marker["date"].as_str().is_some_and(|d| !d.is_empty()));
    assert!(!b.home.join(".hangar/migration.partial.json").exists());

    // De novo: já migrada, nada muda.
    let before = snapshot(&b.home);
    assert_eq!(migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await.unwrap(), Outcome::AlreadyMigrated(Mode::Package));
    assert_eq!(snapshot(&b.home), before);

    // Registro do passo perdido: a próxima rodada o refaz; ilegível, a rodada falha e não o apaga.
    std::fs::remove_file(b.state_dir().join("aplicados.json")).unwrap();
    assert_eq!(migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await.unwrap(), Outcome::AlreadyMigrated(Mode::Package));
    assert!(b.step_applied());
    std::fs::write(b.state_dir().join("aplicados.json"), "{").unwrap();
    let error = migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await.unwrap_err();
    assert!(error.contains("aplicados.json"), "{error}");
    assert_eq!(std::fs::read_to_string(b.state_dir().join("aplicados.json")).unwrap(), "{");
}

#[tokio::test]
async fn migrate_drops_old_kimi_and_codex_hook_entries() {
    let b = Box_::new();
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await.unwrap();
    let kimi = std::fs::read_to_string(b.home.join(".kimi-code/config.toml")).unwrap();
    assert!(!kimi.contains("kimi_state_hook.py"), "{kimi}");
    assert!(kimi.contains("alheio.sh") && kimi.contains("api_key = \"chave\""), "o resto fica: {kimi}");
    assert!(toml::from_str::<toml::Table>(&kimi).is_ok(), "continua TOML válido: {kimi}");
    let codex: serde_json::Value = serde_json::from_slice(&std::fs::read(b.home.join(".codex/hooks.json")).unwrap()).unwrap();
    assert_eq!(codex["hooks"]["Stop"], serde_json::json!([{"hooks": [{"type": "command", "command": "alheio.sh"}]}]));
}

#[tokio::test]
async fn migrate_clean_beta_checkout_becomes_package_of_the_beta_channel() {
    let b = Box_::new();
    sh(&b.checkout, "git checkout -q -b beta && git branch -q -u origin/main");
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    let machine = b.machine(&service, &fetcher);
    let Outcome::DryRun(lines) = migrate(&machine, &health(&service, true), true).await.unwrap() else { panic!("dry-run") };
    assert!(lines[0].contains("canal beta"), "{lines:?}");
    let outcome = migrate(&machine, &health(&service, true), false).await.unwrap();
    assert_eq!(outcome, Outcome::Migrated(Mode::Package));
    assert_eq!(*fetcher.channels.lock().unwrap(), ["beta"]);
}

#[tokio::test]
async fn migrate_edited_or_other_branch_checkout_is_package_and_keeps_the_checkout() {
    for case in ["dirty", "untracked", "branch"] {
        let b = Box_::new();
        match case {
            "dirty" => sh(&b.checkout, "echo mudou > a"),
            "untracked" => sh(&b.checkout, "echo novo > novo.txt"),
            _ => sh(&b.checkout, "git checkout -q -b PM-1"),
        }
        let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
        let outcome = migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await.unwrap();
        assert_eq!(outcome, Outcome::Migrated(Mode::Package), "{case}");
        assert_eq!(*fetcher.channels.lock().unwrap(), ["latest"], "{case}");
        assert_eq!(b.marker().unwrap()["mode"], "package", "{case}");
        assert!(b.checkout.join("backend").exists(), "{case}: o checkout fica no disco");
    }
    let b = Box_::new();
    sh(&b.checkout, "echo mudou > a");
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await.unwrap();
    assert_eq!(std::fs::read_to_string(b.checkout.join("a")).unwrap(), "mudou\n", "a edição fica como estava");
}

#[tokio::test]
async fn migrate_install_with_dev_is_developer_mode_without_download() {
    let b = Box_::new();
    std::fs::write(b.home.join(".hangar").join(DEV_REQUESTED), "").unwrap();
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    let outcome = migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await.unwrap();
    assert_eq!(outcome, Outcome::Migrated(Mode::Developer));
    assert!(b.step_applied());
    assert_eq!(fetcher.calls.load(Ordering::SeqCst), 0, "nada baixado");
    assert!(!b.home.join(".hangar/versions").exists());
    assert_eq!(std::fs::canonicalize(b.current()).unwrap(), std::fs::canonicalize(&b.checkout).unwrap());
    assert!(b.unit().contains("launch backend"));
    assert_eq!(b.marker().unwrap()["mode"], "developer");
    assert_eq!(service.fronts.load(Ordering::SeqCst), 1, "a porta do front passa ao servidor também no modo desenvolvedor");
    assert!(!b.home.join(".hangar").join(DEV_REQUESTED).exists(), "a marca do --dev some depois de usada");
}

#[tokio::test]
async fn migrate_failure_after_data_copy_and_before_start_undoes_everything() {
    let b = Box_::new();
    let before = (snapshot(&b.home), snapshot(&b.checkout.join("backend")));
    // O lançador some depois da conferência: falha logo depois de copiar os dados.
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    let mut machine = b.machine(&service, &fetcher);
    machine.launcher_source = b.home.join("nao-existe");
    let error = migrate(&machine, &health(&service, true), false).await.unwrap_err();
    assert!(error.contains("nao-existe"), "{error}");
    assert_eq!(*service.calls.lock().unwrap(), ["stop", "start"], "o backend de antes volta");
    let after = (snapshot(&b.home), snapshot(&b.checkout.join("backend")));
    // O pacote baixado fica para a próxima tentativa; o resto volta como estava.
    let mut home_after = after.0.clone();
    home_after.retain(|path, _| !path.starts_with(b.home.join(".hangar/versions")) && path != &b.home.join(".hangar/update.lock")
        && path != &b.home.join(".hangar/downloads"));
    assert_eq!(home_after, before.0);
    assert_eq!(after.1, before.1);
}

#[tokio::test]
async fn migrate_server_that_does_not_come_back_undoes_everything() {
    let b = Box_::new();
    let unit = b.unit();
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    let error = migrate(&b.machine(&service, &fetcher), &health(&service, false), false).await.unwrap_err();
    assert!(error.contains("não voltou"), "{error}");
    assert_eq!(*service.calls.lock().unwrap(), ["stop", "start", "stop", "start"]);
    assert_eq!(stop_causes(&service), ["migrate", "rollback"], "a segunda parada é a da volta");
    assert_eq!(b.unit(), unit);
    assert!(std::fs::symlink_metadata(b.current()).is_err());
    assert_eq!(std::fs::read_to_string(b.checkout.join("backend/.env")).unwrap(), "CP_AUTH_TOKEN=segredo\nCP_SERVER_ID=caixa\n");
    assert!(!b.checkout.join("backend/.env").is_symlink());
    assert!(!b.home.join(".hangar/config").join(".env").exists());
    assert!(b.marker().is_none() && !b.home.join(".hangar/migration.partial.json").exists());
}

#[tokio::test]
async fn migrate_undo_points_everything_back_to_the_checkout() {
    let b = Box_::new();
    let (unit, kimi) = (b.unit(), std::fs::read_to_string(b.home.join(".kimi-code/config.toml")).unwrap());
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await.unwrap();
    // Depois da migração o backend novo grava hooks e dados pelo `current`.
    std::fs::write(b.home.join(".hangar/config/.env"), "CP_AUTH_TOKEN=segredo\nCP_SERVER_ID=caixa\nCP_NOVO=1\n").unwrap();
    let current_hook = format!("\n[[hooks]]\nevent = \"Stop\"\ncommand = '\"{}/bin/hangar-server\" kimi-state-hook'\ntimeout = 5\n", b.current().display());
    std::fs::write(b.home.join(".kimi-code/config.toml"), std::fs::read_to_string(b.home.join(".kimi-code/config.toml")).unwrap() + &current_hook).unwrap();

    let service = FakeService::default();
    undo(&b.machine(&service, &fetcher), &health(&service, true)).await.unwrap();
    assert_eq!(*service.calls.lock().unwrap(), ["stop", "start"]);
    assert_eq!(stop_causes(&service), ["migrate"]);
    assert_eq!(b.unit(), unit);
    assert!(std::fs::symlink_metadata(b.current()).is_err());
    assert!(!b.checkout.join("backend/.env").is_symlink());
    assert_eq!(std::fs::read_to_string(b.checkout.join("backend/.env")).unwrap(), "CP_AUTH_TOKEN=segredo\nCP_SERVER_ID=caixa\nCP_NOVO=1\n", "o dado mais novo volta");
    assert!(!b.home.join(".hangar/config/.env").exists());
    assert!(b.checkout.join("backend/launchers").is_dir() && !b.checkout.join("backend/launchers").is_symlink());
    assert_eq!(std::fs::read_link(b.home.join(".local/bin/hangar-send")).unwrap(), b.checkout.join("scripts/hangar-send"));
    assert_eq!(std::fs::read_to_string(b.home.join(".hangar/backend-dir")).unwrap(), format!("{}\n", b.checkout.join("backend").display()));
    assert!(!b.home.join(".hangar/install-root-dir").exists(), "o ponteiro novo que a migração criou sai na volta");
    let kimi_after = std::fs::read_to_string(b.home.join(".kimi-code/config.toml")).unwrap();
    assert!(!kimi_after.contains(&b.current().display().to_string()), "{kimi_after}");
    assert!(kimi_after.contains(&format!("{}/backend/hooks/kimi_state_hook.py", b.checkout.display())), "{kimi_after}");
    assert!(toml::from_str::<toml::Table>(&kimi_after).is_ok());
    assert_eq!(kimi_after.matches("[[hooks]]").count(), kimi.matches("[[hooks]]").count());
    assert!(!b.home.join(".hangar/bin/hangar-launcher").exists());
    assert!(b.marker().is_none());
}

/// O `--undo` apaga o lançador que a migração criou; os hooks que o
/// servidor do pacote gravou chamando ele (Kimi e Codex) saem junto, e os de antes voltam.
#[tokio::test]
async fn migrate_undo_takes_out_the_hooks_that_call_the_removed_launcher() {
    let b = Box_::new();
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await.unwrap();
    let launcher = b.home.join(".hangar/bin/hangar-launcher");
    assert!(launcher.exists());
    let kimi = b.home.join(".kimi-code/config.toml");
    let kimi_hook = format!("\n# hangar: integração da sessão.\n[[hooks]]\nevent = \"TurnStarted\"\ncommand = \"\\\"{}\\\" kimi-state-hook\"\ntimeout = 5\n", launcher.display());
    std::fs::write(&kimi, std::fs::read_to_string(&kimi).unwrap() + &kimi_hook).unwrap();
    let codex = b.home.join(".codex/hooks.json");
    let mut doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&codex).unwrap()).unwrap();
    doc["hooks"]["UserPromptSubmit"] = serde_json::json!([{"hooks": [{"type": "command", "command": format!("\"{}\" nav-hook || exit 0", launcher.display())}]}]);
    std::fs::write(&codex, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();

    let service = FakeService::default();
    undo(&b.machine(&service, &fetcher), &health(&service, true)).await.unwrap();
    assert!(!launcher.exists(), "o lançador era da migração");
    let kimi_after = std::fs::read_to_string(&kimi).unwrap();
    assert!(!kimi_after.contains("hangar-launcher"), "{kimi_after}");
    assert!(kimi_after.contains("alheio.sh") && kimi_after.contains("kimi_state_hook.py"), "{kimi_after}");
    assert!(toml::from_str::<toml::Table>(&kimi_after).is_ok());
    let codex_after = std::fs::read_to_string(&codex).unwrap();
    assert!(!codex_after.contains("hangar-launcher"), "{codex_after}");
    assert!(codex_after.contains("alheio.sh") && codex_after.contains("state_hook.py"), "{codex_after}");
}

#[tokio::test]
async fn migrate_rollback_leaves_everything_when_the_new_backend_does_not_stop() {
    let b = Box_::new();
    let service = FakeService { fail_restop: true, ..FakeService::default() };
    let fetcher = FakeFetcher::default();
    let error = migrate(&b.machine(&service, &fetcher), &health(&service, false), false).await.unwrap_err();
    assert!(error.contains("não parou") && error.contains("migration.partial.json"), "{error}");
    assert_eq!(*service.calls.lock().unwrap(), ["stop", "start", "stop"], "nada sobe por cima do backend que não parou");
    assert!(std::fs::symlink_metadata(b.current()).is_ok(), "a volta não mexeu em nada");
    assert!(b.checkout.join("backend/.env").is_symlink() && b.home.join(".hangar/config/.env").exists());
    assert!(b.home.join(".hangar/migration.partial.json").exists());
}

#[tokio::test]
async fn migrate_rollback_failures_keep_the_record_and_leave_unreadable_files_alone() {
    let b = Box_::new();
    let (home, codex, kimi) = (b.home.clone(), b.home.join(".codex/hooks.json"), b.home.join(".kimi-code/config.toml"));
    let service = FakeService::default();
    // O backend novo mexe antes de a prova falhar: arquivo a mais nos dados, hooks.json torto, config do Kimi sem UTF-8.
    *service.on_start.lock().unwrap() = Some(Box::new(move || {
        std::fs::write(home.join(".hangar/config/novo.txt"), "x").unwrap();
        std::fs::write(&codex, "{ torto").unwrap();
        std::fs::write(&kimi, b"\xff\xfe[[hooks]]").unwrap();
    }));
    let fetcher = FakeFetcher::default();
    let error = migrate(&b.machine(&service, &fetcher), &health(&service, false), false).await.unwrap_err();
    for what in ["hooks.json", "config.toml", ".hangar/config"] { assert!(error.contains(what), "{what}: {error}"); }
    assert!(b.home.join(".hangar/migration.partial.json").exists(), "o registro fica para conferir à mão");
    assert_eq!(std::fs::read(b.home.join(".codex/hooks.json")).unwrap(), b"{ torto", "ilegível não é sobrescrito");
    assert_eq!(std::fs::read(b.home.join(".kimi-code/config.toml")).unwrap(), b"\xff\xfe[[hooks]]");
}

#[tokio::test]
async fn migrate_notes_hook_files_it_could_not_read() {
    let b = Box_::new();
    std::fs::write(b.home.join(".codex/hooks.json"), "{ torto").unwrap();
    std::fs::write(b.home.join(".kimi-code/config.toml"), b"\xff\xfe").unwrap();
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    assert_eq!(migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await.unwrap(), Outcome::Migrated(Mode::Package));
    let notes = b.marker().unwrap()["notes"].to_string();
    assert!(notes.contains("hooks.json") && notes.contains("config.toml"), "{notes}");
}

#[tokio::test]
async fn migrate_dry_run_changes_nothing() {
    let b = Box_::new();
    // O `.git` fica fora: o `git status` da decisão pode só renovar o índice.
    let tree = |b: &Box_| { let mut t = snapshot(&b.checkout); t.retain(|p, _| !p.starts_with(b.checkout.join(".git"))); (snapshot(&b.home), t) };
    let before = tree(&b);
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    let Outcome::DryRun(plan) = migrate(&b.machine(&service, &fetcher), &health(&service, true), true).await.unwrap() else { panic!("sem plano") };
    assert!(plan.iter().any(|l| l.contains("pacote")), "{plan:?}");
    assert!(plan.iter().any(|l| l.contains(".env")), "{plan:?}");
    assert!(service.calls.lock().unwrap().is_empty());
    assert_eq!(fetcher.calls.load(Ordering::SeqCst), 0);
    assert_eq!(tree(&b), before);
}

#[tokio::test]
async fn migrate_without_a_backend_service_is_not_migrated() {
    let b = Box_::new();
    std::fs::remove_file(b.home.join(".config/systemd/user/hangar-backend.service")).unwrap();
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    let outcome = migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await.unwrap();
    assert!(matches!(outcome, Outcome::NotMigrated(_)), "{outcome:?}");
    assert!(service.calls.lock().unwrap().is_empty());
    assert_eq!(b.marker().unwrap()["mode"], "not_migrated");
    assert!(std::fs::symlink_metadata(b.current()).is_err());
}

/// A árvore que a volta tem que devolver: a home sem o que fica de propósito (pacote baixado, trava)
/// e a `backend/` do checkout.
fn restorable(b: &Box_) -> (BTreeMap<PathBuf, String>, BTreeMap<PathBuf, String>) {
    let mut home = snapshot(&b.home);
    home.retain(|path, _| !path.starts_with(b.home.join(".hangar/versions")) && path != &b.home.join(".hangar/update.lock"));
    (home, snapshot(&b.checkout.join("backend")))
}

#[tokio::test]
async fn migrate_refuses_inside_the_backend_service_before_stopping_it() {
    let b = Box_::new();
    let before = restorable(&b);
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    let mut machine = b.machine(&service, &fetcher);
    machine.in_service_group = true;
    let error = migrate(&machine, &health(&service, true), false).await.unwrap_err();
    assert!(error.contains("serviço do backend"), "{error}");
    assert!(service.calls.lock().unwrap().is_empty());
    assert_eq!(fetcher.calls.load(Ordering::SeqCst), 0);
    assert_eq!(restorable(&b), before);
}

#[tokio::test]
async fn migrate_undo_refuses_inside_the_backend_service_before_stopping_it() {
    let b = Box_::new();
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await.unwrap();
    let before = restorable(&b);

    let service = FakeService::default();
    let mut machine = b.machine(&service, &fetcher);
    machine.in_service_group = true;
    let error = undo(&machine, &health(&service, true)).await.unwrap_err();
    assert!(error.contains("serviço do backend"), "{error}");
    assert!(service.calls.lock().unwrap().is_empty(), "o backend não para");
    assert_eq!(restorable(&b), before, "nada foi desfeito");
}

#[tokio::test]
async fn migrate_after_a_killed_run_undoes_it_and_migrates_again() {
    let b = Box_::new();
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    // Morto (SIGKILL) esperando a prova: o futuro some sem volta nenhuma.
    let (machine, probe) = (b.machine(&service, &fetcher), health(&service, false));
    tokio::select! {
        _ = migrate(&machine, &probe, false) => panic!("a prova não devia passar"),
        () = service.started.notified() => {}
    }
    assert!(b.home.join(".hangar/migration.partial.json").exists() && std::fs::symlink_metadata(b.current()).is_ok());

    let service = FakeService::default();
    let outcome = migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await.unwrap();
    assert_eq!(outcome, Outcome::Migrated(Mode::Package));
    assert_eq!(*service.calls.lock().unwrap(), ["stop", "start", "stop", "start"], "desfaz a anterior e migra de novo");
    assert_eq!(stop_causes(&service), ["migrate", "migrate"]);
    assert!(!b.home.join(".hangar/migration.partial.json").exists());
    assert_eq!(b.marker().unwrap()["mode"], "package");
    assert_eq!(std::fs::read_to_string(b.home.join(".hangar/config/.env")).unwrap(), "CP_AUTH_TOKEN=segredo\nCP_SERVER_ID=caixa\n");
    assert_eq!(std::fs::read_link(b.checkout.join("backend/.env")).unwrap(), b.home.join(".hangar/config/.env"));
    let kimi = std::fs::read_to_string(b.home.join(".kimi-code/config.toml")).unwrap();
    assert_eq!(kimi.matches("[[hooks]]").count(), 1, "o hook do checkout sai uma vez só: {kimi}");
}

#[tokio::test]
async fn migrate_interrupted_while_proving_rolls_back_to_the_checkout() {
    let b = Box_::new();
    let before = restorable(&b);
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    // O "sinal" chega quando o backend novo sobe, durante a espera da prova.
    let error = migrate_until(&b.machine(&service, &fetcher), &health(&service, false), false, service.started.notified()).await.unwrap_err();
    assert!(error.contains("interrompida") && error.contains("desfeita"), "{error}");
    assert_eq!(*service.calls.lock().unwrap(), ["stop", "start", "stop", "start"]);
    // Os hooks do Kimi e do Codex voltam, no fim da lista (a volta deles não é byte a byte).
    let hooks = [b.home.join(".kimi-code/config.toml"), b.home.join(".codex/hooks.json")];
    let without_hooks = |mut tree: (BTreeMap<PathBuf, String>, BTreeMap<PathBuf, String>)| { tree.0.retain(|p, _| !hooks.contains(p)); tree };
    assert_eq!(without_hooks(restorable(&b)), without_hooks(before));
    let checkout_hooks = b.checkout.join("backend/hooks").display().to_string();
    for file in &hooks {
        let text = std::fs::read_to_string(file).unwrap();
        assert!(text.contains(&checkout_hooks) && text.contains("alheio.sh"), "{text}");
    }
    assert!(b.marker().is_none());
}

#[tokio::test]
async fn migrate_partial_copy_never_becomes_the_config_entry() {
    use std::os::unix::fs::PermissionsExt;
    let b = Box_::new();
    // Um arquivo ilegível no meio da pasta: a cópia dela falha depois de começar.
    let blocked = b.checkout.join("backend/launchers/y.sh");
    std::fs::write(&blocked, "segredo").unwrap();
    let before = restorable(&b);
    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&blocked).is_ok() { return; } // root lê tudo: o caso não se monta
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    let error = migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await;
    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o644)).unwrap();
    let error = error.unwrap_err();
    assert!(error.contains("launchers"), "{error}");
    let config = b.home.join(".hangar/config");
    assert!(!config.join("launchers").exists(), "cópia parcial com o nome final");
    assert!(std::fs::read_dir(&config).map_or(true, |mut d| d.next().is_none()), "sobrou temporário em {}", config.display());
    assert_eq!(restorable(&b), before);
}

#[tokio::test]
async fn migrate_reads_the_not_migrated_mark_written_by_the_step_script() {
    let b = Box_::new();
    // A linha que scripts/migrar-pacote.sh grava quando não há binário para o sistema.
    std::fs::write(b.home.join(".hangar/migration.json"), format!(
        "{{\"mode\":\"not_migrated\",\"date\":\"2026-10-24T10:00:00-0300\",\"checkout\":\"{}\",\"version\":null,\"reason\":\"sem binário\",\"notes\":[],\"done\":[]}}\n",
        b.checkout.display())).unwrap();
    let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
    let outcome = migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await.unwrap();
    assert_eq!(outcome, Outcome::AlreadyMigrated(Mode::NotMigrated));
    assert!(service.calls.lock().unwrap().is_empty());
}

#[test]
fn migrate_windows_task_runs_the_launcher_resolved_and_quoted() {
    let old = "WScript.Quit CreateObject(\"WScript.Shell\").Run(\"\"\"C:\\h\\backend\\.venv\\Scripts\\python.exe\"\" -m app.main --log \"\"C:\\Users\\Zé\\AppData\\Local\\hangar\\logs\\privado\\hangar-backend.log\"\"\", 0, True)\r\n";
    let launcher = Path::new(r"C:\Users\Zé Silva\.hangar\bin\hangar-launcher.exe");
    let new = vbs_with_launcher(old, launcher, Path::new(r"C:\x.log"));
    assert_eq!(new, "WScript.Quit CreateObject(\"WScript.Shell\").Run(\"\"\"C:\\Users\\Zé Silva\\.hangar\\bin\\hangar-launcher.exe\"\" launch backend --log \"\"C:\\Users\\Zé\\AppData\\Local\\hangar\\logs\\privado\\hangar-backend.log\"\"\", 0, True)\r\n");
    let bytes = encode_vbs(&new);
    assert_eq!(&bytes[..2], &[0xFF, 0xFE], "UTF-16LE com BOM, como o instalador");
    assert_eq!(decode_vbs(&bytes), new);
}

#[test]
fn migrate_windows_shortcuts_go_through_the_current_of_the_profile() {
    let cmd = "@echo off\r\ncall \"%~dp0hangar-python.cmd\" \"C:\\Users\\ze\\hangar\\scripts\\hangar-conta\" %*\r\n";
    let new = retarget(cmd, r"C:\Users\ze\hangar\scripts\", r"%USERPROFILE%\.hangar\current\scripts\", true).unwrap();
    assert_eq!(new, "@echo off\r\ncall \"%~dp0hangar-python.cmd\" \"%USERPROFILE%\\.hangar\\current\\scripts\\hangar-conta\" %*\r\n");
    assert_eq!(retarget(cmd, r"c:\users\ZE\hangar\scripts\", "X\\", true).as_deref(), Some("@echo off\r\ncall \"%~dp0hangar-python.cmd\" \"X\\hangar-conta\" %*\r\n"),
        "o Windows não diferencia caixa");
    assert_eq!(retarget(cmd, r"D:\outro\scripts\", "X", true), None);
}

/// O checkout parado antes da retirada da tela volta com o serviço dela; o novo não tem o que servir.
#[tokio::test]
async fn migrate_undo_returns_the_front_service_only_to_a_checkout_that_still_has_the_web_ui() {
    for web_ui in [true, false] {
        let b = Box_::new();
        if web_ui {
            std::fs::create_dir_all(b.checkout.join("frontend")).unwrap();
            std::fs::write(b.checkout.join("frontend/vite.config.ts"), "").unwrap();
        }
        let (service, fetcher) = (FakeService::default(), FakeFetcher::default());
        migrate(&b.machine(&service, &fetcher), &health(&service, true), false).await.unwrap();
        assert_eq!(service.fronts_back.load(Ordering::SeqCst), 0);
        let service = FakeService::default();
        undo(&b.machine(&service, &fetcher), &health(&service, true)).await.unwrap();
        assert_eq!(service.fronts_back.load(Ordering::SeqCst), usize::from(web_ui), "web_ui={web_ui}");
    }
}

/// Os comandos reais que tiram e devolvem o serviço do front, num shell com `systemctl` falso.
#[test]
fn migrate_front_commands_move_the_unit_aside_and_back() {
    let home = tempfile::tempdir().unwrap();
    let bin = home.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("systemctl"), format!("#!/bin/sh\necho \"$*\" >> '{}/calls'\n", home.path().display())).unwrap();
    sh(&bin, "chmod +x systemctl");
    let unit = home.path().join(".config/systemd/user/hangar-frontend.service");
    std::fs::create_dir_all(unit.parent().unwrap()).unwrap();
    std::fs::write(&unit, "[Service]\nExecStart=npm run preview\n").unwrap();
    let run = |command: String| std::process::Command::new("sh").arg("-c").arg(command)
        .env_clear().env("HOME", home.path()).env("PATH", format!("{}:/usr/bin:/bin", bin.display())).status().unwrap();

    let retire = || retire_front_command(false, Path::new("/x"));
    assert!(run(retire()).success());
    assert!(!unit.exists());
    let aside = home.path().join(".hangar/hangar-frontend.service.pre-pacote");
    assert_eq!(std::fs::read_to_string(&aside).unwrap(), "[Service]\nExecStart=npm run preview\n");
    assert!(run(retire()).success(), "sem a unit, nada a fazer");
    assert!(run(restore_front_command(false)).success());
    assert_eq!(std::fs::read_to_string(&unit).unwrap(), "[Service]\nExecStart=npm run preview\n");
    assert!(!aside.exists());
    assert!(run(restore_front_command(false)).success(), "sem a cópia, nada a fazer");
    let calls = std::fs::read_to_string(home.path().join("calls")).unwrap();
    assert_eq!(calls.lines().collect::<Vec<_>>(), ["--user disable --now hangar-frontend.service", "--user daemon-reload",
        "--user daemon-reload", "--user enable --now hangar-frontend.service"]);
}

/// O aviso da migração: migrada vale o aceite; não migrada com o passo já rodado volta mesmo aceita (a migração
/// aceita falhou, ou o script não leu o aceite), menos enquanto migra.
#[test]
fn migrate_pending_mode_comes_back_until_the_machine_migrates() {
    let home = tempfile::tempdir().unwrap();
    let hangar = home.path().join(".hangar");
    std::fs::create_dir_all(&hangar).unwrap();
    let layout = Layout::new(home.path());
    assert_eq!(pending_mode(home.path()), None, "nada rodou: sem aviso pendente");

    std::fs::write(crate::update::offered_file(&layout), "x").unwrap();
    assert_eq!(pending_mode(home.path()), Some(None));
    crate::update::accept(&layout, &[STEP_ID.to_owned()]).unwrap();
    assert_eq!(pending_mode(home.path()), Some(None), "aceita e não migrada: o aviso volta");
    std::fs::write(hangar.join(PARTIAL), "{}").unwrap();
    assert_eq!(pending_mode(home.path()), None, "migrando agora");
    std::fs::remove_file(hangar.join(PARTIAL)).unwrap();

    let record = |mode: &str, checkout: &str| std::fs::write(hangar.join(MARKER), serde_json::json!({"mode": mode, "date": "x",
        "checkout": checkout, "version": null, "reason": null, "notes": [], "done": []}).to_string()).unwrap();
    record("developer", "/c");
    assert_eq!(pending_mode(home.path()), None, "migrada e aceita");
    crate::update::unaccept(&layout, &[STEP_ID.to_owned()]).unwrap();
    assert_eq!(pending_mode(home.path()), Some(Some(Mode::Developer)), "migrada sem ver o aviso");
    record("package", "");
    assert_eq!(pending_mode(home.path()), None, "instalação nova pelo pacote");
}

/// Decisão 1: o lançador estável não fica congelado — cada versão com `bin/` o renova; máquina sem
/// o lançador e versão sem `bin/` (modo desenvolvedor) ficam como estão.
#[test]
fn every_version_refreshes_the_stable_launcher() {
    let dir = tempfile::tempdir().unwrap();
    let (home, version) = (dir.path().join("home"), dir.path().join("versions/0.1.0.6"));
    let exe = if cfg!(windows) { "hangar-server.exe" } else { "hangar-server" };
    std::fs::create_dir_all(version.join("bin")).unwrap();
    std::fs::write(version.join("bin").join(exe), b"novo").unwrap();
    let launcher = launcher_path(&home, cfg!(windows));
    assert_eq!(refresh_launcher(&home, &version, cfg!(windows)), Ok(false), "sem lançador não cria um");
    assert!(!launcher.exists());
    std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
    std::fs::write(&launcher, b"velho").unwrap();
    assert_eq!(refresh_launcher(&home, &version, cfg!(windows)), Ok(true));
    assert_eq!(std::fs::read(&launcher).unwrap(), b"novo");
    assert_eq!(refresh_launcher(&home, &version, cfg!(windows)), Ok(false), "igual não regrava");
    let checkout = dir.path().join("checkout");
    std::fs::create_dir_all(&checkout).unwrap();
    assert_eq!(refresh_launcher(&home, &checkout, cfg!(windows)), Ok(false));
    assert_eq!(std::fs::read(&launcher).unwrap(), b"novo");
    // Versão que sobe direto sem o binário: o lançador fica, mas a falha aparece.
    let broken = dir.path().join("versions/0.1.0.7");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("manifest.json"), r#"{"version":"0.1.0.7","boot":"direct"}"#).unwrap();
    let error = refresh_launcher(&home, &broken, cfg!(windows)).unwrap_err();
    assert!(error.starts_with("launcher_source_missing: "), "{error}");
    assert_eq!(std::fs::read(&launcher).unwrap(), b"novo");
}

/// O lançador que não entra no lugar do antigo devolve o antigo ao nome; a tarefa nunca aponta para o nada.
#[test]
fn a_launcher_that_fails_to_enter_puts_the_old_one_back() {
    let dir = tempfile::tempdir().unwrap();
    let (tmp, target) = (dir.path().join("hangar-launcher.new"), dir.path().join("hangar-launcher.exe"));
    std::fs::write(&tmp, b"novo").unwrap();
    std::fs::write(&target, b"velho").unwrap();
    let mut calls = 0;
    let error = replace_aside(&tmp, &target, &mut |from, to| {
        calls += 1;
        if calls == 2 { Err(std::io::Error::other("em uso")) } else { std::fs::rename(from, to) }
    }).unwrap_err();
    assert!(error.to_string().contains("em uso"), "{error}");
    assert_eq!(std::fs::read(&target).unwrap(), b"velho", "o antigo voltou ao nome");
    assert!(!target.with_extension("old").exists());

    // Nem o antigo volta: o erro diz onde ele ficou.
    let mut calls = 0;
    let error = replace_aside(&tmp, &target, &mut |from, to| {
        calls += 1;
        if calls >= 2 { Err(std::io::Error::other("em uso")) } else { std::fs::rename(from, to) }
    }).unwrap_err();
    assert!(error.to_string().contains("não voltou"), "{error}");
    assert_eq!(std::fs::read(target.with_extension("old")).unwrap(), b"velho");

    // O caminho bom: o novo entra e o antigo fica em `.old`.
    std::fs::rename(target.with_extension("old"), &target).unwrap();
    replace_aside(&tmp, &target, &mut |from, to| std::fs::rename(from, to)).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"novo");
}

/// Responde com `code` a todo comando e anota o que rodou.
struct Answers { code: i32, ran: Mutex<Vec<String>> }

impl StepRunner for Answers {
    fn run(&self, command: &str, _cwd: &Path) -> crate::update::StepRun {
        self.ran.lock().unwrap().push(command.to_owned());
        crate::update::StepRun { code: Some(self.code), output: "Access denied".into() }
    }
}

/// O serviço real grava a marca da migração antes de parar o backend, no systemd e no Windows; a
/// parada recusada com o servidor ainda de pé a apaga.
#[test]
fn migrate_system_service_marks_the_stop_intent_before_stopping() {
    let file = |home: &Path| home.join(".hangar").join(crate::update::stop_intent::FILE);
    let machine = |windows: bool, code: i32| {
        let dir = tempfile::tempdir().unwrap();
        crate::update::stop_intent::mark_this_process_running(&dir.path().join(".hangar"), "agora");
        let runner = Arc::new(Answers { code, ran: Mutex::default() });
        let service = SystemService { runner: runner.clone(), windows, checkout: dir.path().join("checkout"), port: 8765, home: dir.path().to_path_buf() };
        (dir, runner, service)
    };
    for windows in [false, true] {
        let (dir, runner, service) = machine(windows, 0);
        service.stop(intent("migrate")).unwrap();
        let written: serde_json::Value = serde_json::from_slice(&std::fs::read(file(dir.path())).unwrap()).unwrap();
        assert_eq!((written["tipo"].as_str(), written["causa"].as_str(), written["pid"].as_u64()), (Some("update"), Some("migrate"), Some(u64::from(std::process::id()))), "windows={windows}");
        let ran = runner.ran.lock().unwrap();
        assert!(ran.len() == 1 && ran[0].contains(if windows { "-NoStart" } else { "systemctl --user stop" }), "{ran:?}");
    }
    let (dir, _runner, service) = machine(false, 1);
    assert!(service.stop(intent("rollback")).unwrap_err().contains("Access denied"));
    assert!(!file(dir.path()).exists(), "parada recusada com o servidor ainda de pé");
}
