//! Uma instalação por vez; a consulta recebe um retrato completo de cada publicação.
use super::{commands, health, opencode_data, service::Service};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct State {
    diary: Option<std::path::PathBuf>,
    operation: String,
    generation: u64,
    closed: bool,
    value: Value,
    workers: Vec<tokio::task::JoinHandle<()>>,
}
pub struct Installer {
    state: Mutex<State>,
    finished: tokio::sync::watch::Sender<bool>,
}
#[derive(Debug)]
pub enum StartError {
    Unsupported,
    Busy(String),
    Closed,
}
impl Default for Installer {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                diary: None,
                operation: String::new(),
                generation: 0,
                closed: false,
                value: empty(),
                workers: vec![],
            }),
            finished: tokio::sync::watch::channel(false).0,
        }
    }
}
fn empty() -> Value {
    json!({"fase":"ocioso","harness":null,"etapa":null,"passo":0,"total":4,"log":[],"avisos":[],"ok":null,"erro":null})
}
impl Installer {
    pub fn status(&self) -> Value {
        let mut value = self.state.lock().unwrap().value.clone();
        value["comandos"] = commands::public(cfg!(windows));
        value["manual"] = commands::manual();
        value
    }
    pub fn start(self: &Arc<Self>, service: Service, cli: &str) -> Result<Value, StartError> {
        let argv = commands::command(cli, cfg!(windows)).ok_or(StartError::Unsupported)?;
        let mut state = self.state.lock().unwrap();
        if state.closed {
            return Err(StartError::Closed);
        }
        if state.value["fase"] == "rodando" {
            if state.value["harness"] != cli {
                return Err(StartError::Busy(
                    state.value["harness"].as_str().unwrap_or_default().into(),
                ));
            }
            drop(state);
            return Ok(self.status());
        }
        state.diary = hangar_core::diag::diary_dir_in(&service.accounts.env);
        state.operation = hangar_core::ids::uuid4(&hangar_core::ids::random_hex(16));
        state.generation += 1;
        let generation = state.generation;
        state.value = empty();
        state.value["fase"] = json!("rodando");
        state.value["harness"] = json!(cli);
        state.value["etapa"] = json!("comando");
        state.value["passo"] = json!(1);
        let owner = self.clone();
        let cli = cli.to_owned();
        let worker = tokio::spawn(async move {
            let run_owner = owner.clone();
            let task =
                tokio::spawn(
                    async move { run_owner.execute(generation, service, &cli, argv).await },
                );
            match task.await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => owner.fail(generation, None, &error),
                Err(error) => owner.fail(
                    generation,
                    None,
                    &format!("a instalação foi interrompida: {error}"),
                ),
            }
        });
        state.workers.retain(|worker| !worker.is_finished());
        state.workers.push(worker);
        let mut status = state.value.clone();
        status["comandos"] = commands::public(cfg!(windows));
        status["manual"] = commands::manual();
        drop(state);
        Ok(status)
    }
    pub async fn shutdown(self: &Arc<Self>) {
        let mut completion = self.finished.subscribe();
        {
            let mut state = self.state.lock().unwrap();
            if !state.closed {
                state.closed = true;
                let workers = std::mem::take(&mut state.workers);
                let owner = self.clone();
                tokio::spawn(async move {
                    for worker in workers {
                        let _ = worker.await;
                    }
                    owner.finished.send_replace(true);
                });
            }
        }
        while !*completion.borrow_and_update() {
            if completion.changed().await.is_err() {
                break;
            }
        }
    }
    fn publish(&self, generation: u64, fields: Value) {
        let mut state = self.state.lock().unwrap();
        if state.generation != generation {
            return;
        }
        for (key, value) in fields.as_object().unwrap() {
            state.value[key] = value.clone();
        }
        if ["fase", "etapa", "ok", "avisos"]
            .iter()
            .any(|key| fields.get(*key).is_some())
        {
            let failed = state.value["ok"] == false;
            hangar_core::diag::record_blocking(
                state.diary.as_deref(),
                &[
                    json!({"evento":"harness.instalacao","nivel":if failed{"erro"}else{"ok"},"operacao":state.operation,"provider":state.value["harness"],"etapa":state.value["etapa"],"codigo":if failed{"falhou"}else{state.value["fase"].as_str().unwrap_or("ocioso")},"quantidade":state.value["avisos"].as_array().map_or(0,Vec::len)}),
                ],
                "instalação do harness",
            );
        }
    }
    fn step(&self, generation: u64, name: &str) {
        let step = ["comando", "conferir", "wrapper", "ajustes"]
            .iter()
            .position(|s| *s == name)
            .unwrap()
            + 1;
        self.publish(
            generation,
            json!({"fase":"rodando","etapa":name,"passo":step}),
        );
    }
    fn fail(&self, generation: u64, step: Option<&str>, message: &str) {
        let step = step.map(str::to_owned).unwrap_or_else(|| {
            self.state.lock().unwrap().value["etapa"]
                .as_str()
                .unwrap_or("comando")
                .into()
        });
        self.publish(
            generation,
            json!({"fase":"pronto","ok":false,"etapa":step,"erro":message}),
        );
    }
    fn log(&self, generation: u64, text: &str) {
        let mut state = self.state.lock().unwrap();
        if state.generation != generation {
            return;
        }
        let lines = state.value["log"].as_array_mut().unwrap();
        let parts = split_lines(text);
        if parts.is_empty() {
            lines.push(json!(text));
        } else {
            lines.extend(parts.into_iter().map(|s| json!(s)));
        }
        if lines.len() > 400 {
            lines.drain(..lines.len() - 400);
        }
    }
    async fn run(
        self: &Arc<Self>,
        generation: u64,
        service: &Service,
        args: Vec<String>,
    ) -> Result<i32, String> {
        let env = service.accounts.env.base.clone();
        let cwd = service.repo.clone();
        let owner = self.clone();
        tokio::task::spawn_blocking(move || {
            hangar_session_base::update::process::run_with_env(
                &args,
                &cwd,
                Duration::from_secs(900),
                &env,
                &|text| owner.log(generation, text),
            )
        })
        .await
        .map_err(|e| e.to_string())?
        .map(|p| p.code)
        .map_err(|e| e.to_string())
    }
    async fn card(service: &Service, cli: &str) -> Result<Option<Value>, String> {
        Ok(service
            .diagnose()
            .await?
            .as_array()
            .and_then(|cards| cards.iter().find(|c| c["id"] == cli))
            .cloned())
    }
    async fn execute(
        self: &Arc<Self>,
        generation: u64,
        service: Service,
        cli: &str,
        argv: Vec<String>,
    ) -> Result<(), String> {
        let argv = commands::resolve(argv, &service.accounts.env)?;
        if cli == "opencode" {
            let env = service.accounts.env.clone();
            let copy = tokio::task::spawn_blocking(move || opencode_data::back_up(&env)).await.map_err(|e| e.to_string())??;
            if let Some(copy) = copy { self.log(generation, &format!("[cópia] dados do OpenCode em {}", copy.display())); }
        }
        let code = self.run(generation, &service, argv).await?;
        if code != 0 {
            self.fail(
                generation,
                Some("comando"),
                &format!("o instalador saiu com {code}"),
            );
            return Ok(());
        }
        self.step(generation, "conferir");
        let program = commands::program(cli);
        service.probe.invalidate_cli(program);
        let card = Self::card(&service, cli).await?;
        if !card.as_ref().is_some_and(|c| c["instalado"] == true) {
            self.fail(generation,Some("conferir"),&format!("o comando terminou, mas o CLI não aparece nem no PATH deste serviço ({}) nem na pasta de config dele",service.accounts.env.base.get("PATH").map(String::as_str).unwrap_or_default()));
            return Ok(());
        }
        let unfit = card.as_ref().and_then(|card| card["itens"].as_array()?.iter().find(|item| item["id"] == "versao" && item["ok"] == false));
        if let Some(item) = unfit {
            let version = item["params"]["versao"].as_str().unwrap_or("não informada");
            let path = hangar_session_base::cli_probe::resolve_program(program, &service.accounts.env).unwrap_or_default();
            self.fail(generation, Some("conferir"), &format!("o comando terminou, mas o {program} que este serviço encontra ({}) não serve (versão: {version})", path.display()));
            return Ok(());
        }
        self.step(generation, "wrapper");
        if !commands::has_wrapper(cli) {
            self.log(generation, &format!("[wrapper] {program} não usa wrapper"));
        } else if cfg!(windows) {
            if health::wrapper(&service.accounts.env, program, true)["ok"] != true {
                let result = service.repair("wrapper").await.map_err(|e| e.message)?;
                self.log(generation, &format!("$ wrapper\n{result}"));
                if health::wrapper(&service.accounts.env, program, true)["ok"] == false {
                    self.fail(
                        generation,
                        Some("wrapper"),
                        "o perfil do PowerShell continua sem o wrapper",
                    );
                    return Ok(());
                }
            } else {
                self.log(
                    generation,
                    &format!("[wrapper] {program} já é carregado pelo perfil do PowerShell"),
                );
            }
        } else {
            match service.wrapper_command() {
                Err(error) => {
                    self.log(generation, &format!("[wrapper pulado] {error}"));
                    self.publish(
                        generation,
                        json!({"avisos":[format!("a etapa do wrapper foi pulada: {error}")]}),
                    );
                }
                Ok(args) => {
                    let code = self.run(generation, &service, args).await?;
                    if code != 0 {
                        self.fail(
                            generation,
                            Some("wrapper"),
                            &format!("o instalador dos wrappers saiu com {code}"),
                        );
                        return Ok(());
                    }
                    let item = health::wrapper(&service.accounts.env, program, false);
                    if item["ok"] == false {
                        self.fail(
                            generation,
                            Some("wrapper"),
                            &format!(
                                "o instalador rodou, mas o wrapper continua faltando em: {}",
                                item["params"]["lista"].as_str().unwrap_or("?")
                            ),
                        );
                        return Ok(());
                    }
                }
            }
        }
        self.step(generation, "ajustes");
        let card = Self::card(&service, cli).await?.or(card).unwrap();
        let pending = card["itens"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item["conserto"].as_str())
            .collect::<Vec<_>>();
        for (index, id) in pending.iter().enumerate() {
            match service.repair(id).await {
                Ok(done) => self.log(generation, &format!("$ {id}\n{done}")),
                Err(error) => {
                    let remaining = &pending[index + 1..];
                    let suffix = if remaining.is_empty() {
                        String::new()
                    } else {
                        format!("; não cheguei a rodar: {}", remaining.join(", "))
                    };
                    self.fail(
                        generation,
                        Some("ajustes"),
                        &format!("{id}: {}{suffix}", error.message),
                    );
                    return Ok(());
                }
            }
        }
        self.publish(generation, json!({"fase":"pronto","ok":true,"erro":null}));
        Ok(())
    }
}
fn split_lines(text: &str) -> Vec<&str> {
    let mut output = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if matches!(
            ch,
            '\n' | '\r'
                | '\u{b}'
                | '\u{c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        ) {
            output.push(&text[start..index]);
            start = index + ch.len_utf8();
            if ch == '\r' && chars.peek().is_some_and(|(_, c)| *c == '\n') {
                let (i, c) = chars.next().unwrap();
                start = i + c.len_utf8();
            }
        }
    }
    if start < text.len() {
        output.push(&text[start..]);
    }
    output
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn harness_functional_log_is_bounded_and_old_generation_cannot_publish() {
        let installer = Installer::default();
        installer.log(0, "a\r\nb\rc\u{85}d\u{2028}");
        assert_eq!(installer.status()["log"], json!(["a", "b", "c", "d"]));
        installer.log(1, "outra rodada");
        assert_eq!(installer.status()["log"].as_array().unwrap().len(), 4);
        for _ in 0..410 {
            installer.log(0, "linha");
        }
        assert_eq!(installer.status()["log"].as_array().unwrap().len(), 400);
    }

    /// Um `npm` que põe no PATH um `opencode` desta versão, sobre dados que já estavam lá.
    async fn install_opencode(home: &std::path::Path, version: &str) -> (Service, Value) {
        let bin = home.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(home.join(".local/share/opencode")).unwrap();
        std::fs::write(home.join(".local/share/opencode/auth.json"), "antigo").unwrap();
        std::fs::write(home.join(".bashrc"), "").unwrap();
        hangar_core::terminal_process::write_test_executable(&bin.join("npm"), format!(
            "#!/bin/sh\nprintf '#!/bin/sh\\necho {version}\\n' > '{0}'\n/bin/chmod 755 '{0}'\n", bin.join("opencode").display()));
        let env = hangar_accounts_service::accounts::environment::AccountEnvironment::from_pairs([
            ("HOME", home.display().to_string()), ("PATH", bin.display().to_string())]);
        let service = Service { accounts: hangar_accounts_service::accounts::AccountService::new(env), repo: home.to_owned(),
            probe: Default::default(), runtime: None, device: None };
        assert_eq!(Installer::card(&service, "opencode").await.unwrap().unwrap()["instalado"], false, "só dados não é instalado");
        let installer = Arc::new(Installer::default());
        installer.start(service.clone(), "opencode").unwrap();
        installer.shutdown().await;
        (service, installer.status())
    }

    #[tokio::test]
    async fn opencode_installs_without_a_wrapper_and_keeps_a_copy_of_the_old_data() {
        let home = tempfile::tempdir().unwrap();
        let (service, status) = install_opencode(home.path(), "opencode v2.6.7").await;
        assert_eq!((&status["ok"], &status["erro"], &status["avisos"]), (&json!(true), &Value::Null, &json!([])), "{status}");
        assert_eq!(std::fs::read_to_string(home.path().join(".local/share/opencode-hangar-backup-1/auth.json")).unwrap(), "antigo");
        let card = Installer::card(&service, "opencode").await.unwrap().unwrap();
        assert_eq!((&card["instalado"], &card["itens"][0]["ok"]), (&json!(true), &json!(true)));
    }

    #[tokio::test]
    async fn an_old_opencode_left_in_the_path_is_not_a_finished_install() {
        let home = tempfile::tempdir().unwrap();
        let (_, status) = install_opencode(home.path(), "1.19.6").await;
        assert_eq!((&status["ok"], &status["etapa"]), (&json!(false), &json!("conferir")), "{status}");
        assert!(status["erro"].as_str().unwrap().contains("1.19.6"));
        let home = tempfile::tempdir().unwrap();
        let (_, status) = install_opencode(home.path(), "saida-qualquer").await;
        assert!(!status["erro"].as_str().unwrap().contains("saida-qualquer"), "a saída do programa não vai para o erro");
    }
}
