//! Sequência do checkout e compensação antes de publicar sucesso.
use super::{
    Service,
    releases::{self, Source},
    tail,
};
use serde_json::{Value, json};
use crate::update::executor::{TASK_RESTART, TASK_UPDATE, round_start};
use crate::update::stop_intent::RestartIntent;
use hangar_api::status::ExitKind;
fn panic_cause(payload: &(dyn std::any::Any + Send)) -> String {
    payload.downcast_ref::<String>().cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|text| (*text).to_owned()))
        .unwrap_or_else(|| "a atualização foi interrompida por uma falha interna".into())
}
const STEPS: [(&str, &str); 6] = [
    ("resguardar", "Guardando o que estava aqui"),
    ("codigo", "Puxando o código novo"),
    ("passos", "Aplicando o que a versão pede"),
    ("instalar", "Instalando dependências"),
    ("reiniciar", "Reiniciando o servidor"),
    ("nativo", "Atualizando o app desta máquina"),
];
impl Service {
    pub fn shell_changed(&self, from: &str, to: &str) -> bool {
        if from.is_empty() || to.is_empty() || from == to || !self.root.join("shell/node_modules/electron").is_dir() { return false; }
        match self.git(&["diff", "--name-only", &format!("{from}..{to}"), "--", "shell/"], 30) {
            Ok(output) if output.code == 0 => output.stdout.lines().any(|line| !line.is_empty() && !line.ends_with(".test.cjs")),
            _ => true,
        }
    }
    fn step(&self, key: &str) -> Result<(),String> {
        let index = STEPS.iter().position(|(k, _)| *k == key).unwrap_or(0);
        self.state().try_write(json!({"fase":"rodando","etapa":key,"passo":index+1,"total":STEPS.len(),"texto":STEPS[index].1,"etapa_inicio":chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string()}))
    }
    /// O passo que falhou fica no estado com os campos do motor de pacote: a telemetria e o relatório os leem.
    fn step_error(&self, error: &crate::update::UpdateError) -> String {
        crate::update::record_step_failure(&self.state(), error);
        self.state().write(json!({"codigo": error.code()}));
        error.to_string()
    }
    fn failed(&self, message: &str, port: u16, up: Option<bool>) -> super::super::StateSnapshot {
        if let Err(error)=self.state().try_write(json!({"fase":"pronto","ok":false,"erro":message,"voltou":false,"no_ar":up.unwrap_or_else(||self.up(port,5))})) {return super::super::StateSnapshot::failure(error);}
        self.state().read()
    }
    fn rollback(&self, commit: &str, message: &str, topology: &str, port: u16, branch: &str, source: &(dyn Source + Sync), platform: Option<&str>) -> super::super::StateSnapshot {
        if let Err(error)=self.state().try_write(json!({"fase":"rodando","texto":"Voltando para a versão anterior"})) {return super::super::StateSnapshot::failure(error);}
        let result = (|| -> Result<(), String> {
            if !branch.is_empty()
                && self
                    .git(&["rev-parse", "--abbrev-ref", "HEAD"], 30)?
                    .stdout
                    .trim()
                    != branch
            {
                let output = self.git(&["checkout", "-f", branch], 120)?;
                if output.code != 0 {
                    return Err(format!(
                        "{message}; e nao consegui voltar para a branch {branch}: {}",
                        tail(&output, 12)
                    ));
                }
                self.mark_channel(branch);
            }
            let output = self.git(&["reset", "--hard", commit], 120)?;
            if output.code != 0 {
                return Err(format!(
                    "{message}; e nao consegui voltar pra versao anterior: {}",
                    tail(&output, 12)
                ));
            }
            Ok(())
        })();
        if let Err(error) = result {
            return self.failed(&error, port, Some(false));
        }
        if let Some(platform) = platform {
            for warning in releases::restore(&self.home.join(".hangar/bin"), platform) {
                self.state().warn(&warning);
            }
        }
        if let Err(error) = self
            .restore_dist()
            .and_then(|_| self.prepare(topology, false, None, source, platform))
            .and_then(|_| self.restart_service(topology, port, RestartIntent::new(ExitKind::Update, "rollback").between(None, Some(commit))))
        {
            return self.failed(
                &format!("{message}; e a volta para a versao anterior tambem falhou: {error}"),
                port,
                None,
            );
        }
        if let Err(error)=self.state().try_write(json!({"fase":"pronto","ok":false,"erro":message,"voltou":true,"no_ar":self.up(port,30)})) {return super::super::StateSnapshot::failure(error);}
        self.state().read()
    }
    pub fn execute(
        &self,
        port: u16,
        source: &(dyn Source + Sync),
        platform: Option<&str>,
    ) -> super::super::StateSnapshot {
        let mut engine = self.clone();
        engine.writing = true;
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            engine.execute_inner(port, source, platform)
        }));
        if let Err(error)=self.release_turn(){tracing::warn!(code="update_lock_unavailable",error = &error as &dyn std::error::Error,"trava da atualização não removida");}
        match outcome {
            Ok(value) => value,
            Err(payload) => engine.failed(
                &panic_cause(payload.as_ref()),
                port,
                None,
            ),
        }
    }
    fn execute_inner(
        &mut self,
        port: u16,
        source: &(dyn Source + Sync),
        platform: Option<&str>,
    ) -> super::super::StateSnapshot {
        let backend = self
            .environment
            .get("HANGAR_UPDATE_BACKEND_PID")
            .and_then(|v| v.parse::<u32>().ok());
        if let Err(error)=self.state().try_write(round_start(TASK_UPDATE,json!({"fase":"rodando","ok":null,"erro":null,"resgate":null,"voltou":null,"no_ar":null,"commit_de":"","codigo":null,"passo_falhou":null,"passo_saida":null,"pid":std::process::id(),"backend_pid":backend,"reiniciar_manual":false,"shell_mudou":false,"waiting_for_server_build":false,"request_id":null,"log":[],"avisos":[]}))) {return super::super::StateSnapshot::failure(error);}
        let pre = match self.preflight() {
            Ok(pre) => pre,
            Err(e) => return self.failed(&e, port, None),
        };
        let from = pre["commit"].as_str().unwrap_or("");
        let target = pre["alvo"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("main");
        let branch = pre["branch"].as_str().unwrap_or("");
        let topology = pre["topologia"].as_str().unwrap_or("manual");
        if let Err(error)=self.state().try_write(json!({"commit_de":from})) {return super::super::StateSnapshot::failure(error);}
        if pre["branch_de_trabalho"] == true {
            return self.failed(&format!("este checkout esta na branch '{branch}', e a atualizacao alinha o disco com origin/{target} — troque para a {target} antes de atualizar"),port,None);
        }
        if pre["pode"] != true {
            let missing = pre["faltando"]
                .as_array()
                .map(|v| {
                    v.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| pre["erro"].as_str().unwrap_or("desconhecido").into());
            return self.failed(
                &format!("falta o que a atualizacao precisa: {missing}"),
                port,
                None,
            );
        }
        if target != "main" {
            match self.git(
                &[
                    "ls-remote",
                    "--exit-code",
                    "origin",
                    &format!("refs/heads/{target}"),
                ],
                60,
            ) {
                Ok(output) if output.code == 0 => {}
                Ok(output) => {
                    let reason = if output.code == 2 {
                        "nao existe no origin".into()
                    } else {
                        format!("nao pode ser consultada no origin ({})", tail(&output, 4))
                    };
                    return self.failed(
                        &format!(
                            "a branch '{target}' (CP_UPDATE_BRANCH) {reason}; nada foi alterado"
                        ),
                        port,
                        None,
                    );
                }
                Err(e) => return self.failed(&e, port, None),
            }
        }
        self.environment
            .insert("HANGAR_UPDATE_OWNS_RUST".into(), "1".into());
        let prepared = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), String> {
            if let Some(platform) = platform {
                let errors = releases::discard(&self.home.join(".hangar/bin"), platform);
                if !errors.is_empty() {
                    return Err(errors.join("; "));
                }
            }
            self.step("resguardar")?;
            if let Some(rescue) = self.rescue(&pre)? {
                self.state().try_write(json!({"resgate":rescue}))?;
            }
            self.step("codigo")?;
            let release = self.pull(&pre, source, platform)?;
            let to = self
                .git(&["rev-parse", "HEAD"], 30)?
                .stdout
                .trim()
                .to_owned();
            self.state().try_write(json!({"commit_para":to,"shell_mudou":self.shell_changed(from, &to)}))?;
            if let Some((published, protocol)) = release
                .as_ref()
                .and_then(|r| self.release_binary(r, platform.unwrap_or("")))
            {
                if self.protocol_at("HEAD") != Some(protocol) {
                    self.state().warn(&format!("o binário do Rust publicado para este sistema (commit {}) fala outro contrato que este código; o Python atende sozinho até sair o binário novo",&published[..8]));
                }
            }
            self.step("passos")?;
            let runner = super::super::ShellRunner {
                timeout: std::time::Duration::from_secs(600),
            };
            super::super::steps::apply_checkout_steps(
                &self.root,
                &self.home,
                &self.state_dir,
                &runner,
                &self.state(),
                true,
            )
            .map_err(|e| self.step_error(&e))?;
            self.step("instalar")?;
            self.prepare(topology, true, release.as_ref(), source, platform)
        })).unwrap_or_else(|payload| Err(panic_cause(payload.as_ref())));
        if let Err(mut error) = prepared {
            if !from.is_empty()
                && self
                    .git(&["rev-parse", "HEAD"], 30)
                    .is_ok_and(|v| v.stdout.trim() != from)
            {
                return self.rollback(from, &error, topology, port, branch, source, platform);
            }
            let current = self
                .git(&["rev-parse", "--abbrev-ref", "HEAD"], 30)
                .map(|v| v.stdout.trim().to_owned())
                .unwrap_or_default();
            if !current.is_empty() && !branch.is_empty() && current != branch {
                error.push_str(&format!(" (o checkout ficou na branch {current})"));
            }
            return self.failed(&error, port, None);
        }
        let before = self.server_pid(topology, port);
        if let Err(error)=self.step("reiniciar") {return super::super::StateSnapshot::failure(error);}
        let to = self.state().read().get("commit_para").and_then(Value::as_str).map(str::to_owned);
        let intent = RestartIntent::new(ExitKind::Update, "checkout").between(Some(from), to.as_deref());
        if let Err(error) = self.restart_service(topology, port, intent) {
            return self.rollback(
                from,
                &format!("o servidor nao reiniciou: {error}"),
                topology,
                port,
                branch,
                source,
                platform,
            );
        }
        if self.state().read().get("reiniciar_manual") != Some(&Value::Bool(true)) {
            if !self.up(port, 30) {
                return self.rollback(
                    from,
                    "o servidor nao respondeu depois de reiniciar",
                    topology,
                    port,
                    branch,
                    source,
                    platform,
                );
            }
            if let Some(before) = before {
                if self.server_pid(topology, port) == Some(before) {
                    return self.rollback(from,&format!("o servidor nao reiniciou: o processo na porta e o mesmo de antes (pid {before})"),topology,port,branch,source,platform);
                }
            }
        }
        if let Err(error)=self.step("nativo") {return super::super::StateSnapshot::failure(error);}
        self.update_native(target, port, source);
        let _ = std::fs::remove_dir_all(self.root.join("frontend/.dist-velho"));
        if let Some(platform) = platform {
            for warning in releases::discard(&self.home.join(".hangar/bin"), platform) {
                self.state().warn(&warning);
            }
        }
        if let Err(error)=self.state().try_write(json!({"fase":"pronto","ok":true,"texto":"Atualizado"})) {return super::super::StateSnapshot::failure(error);}
        self.state().read()
    }
}
impl Service {
    pub fn execute_restart(&self,port:u16,request:&str,source:&dyn Source)->super::super::StateSnapshot {
        let outcome=self.execute_restart_inner(port,request,source);
        if let Err(error)=self.release_turn(){tracing::warn!(code="update_lock_unavailable",error = &error as &dyn std::error::Error,"trava da atualização não removida");}
        outcome
    }
    fn execute_restart_inner(
        &self,
        port: u16,
        request: &str,
        source: &dyn Source,
    ) -> super::super::StateSnapshot {
        let mut service = self.clone();
        service.writing = true;
        if let Err(error)=service.state().try_write(round_start(TASK_RESTART,json!({"fase":"rodando","ok":null,"erro":null,"voltou":null,"no_ar":null,"resgate":null,"pid":std::process::id(),"reinicio_erro":null,"avisos":[],"log":[],"commit_de":"","reiniciar_manual":false,"shell_mudou":false,"waiting_for_server_build":false,"request_id":request}))) {return super::super::StateSnapshot::failure(error);}
        let result = (|| -> Result<(), String> {
            service.state().try_write(json!({"fase":"rodando","etapa":"tela","passo":1,"total":2,"texto":"Trocando a tela pelo build publicado","etapa_inicio":chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string()}))?;
            if let Some(warning) = service.update_dist(source)? {
                service.state().warn(&warning);
            }
            service.state().try_write(json!({"fase":"rodando","etapa":"reiniciar","passo":2,"total":2,"texto":"Reiniciando o servidor","etapa_inicio":chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string()}))?;
            let topology = service.topology();
            let before = service.server_pid(topology, port);
            service.restart_service(topology, port, RestartIntent::new(ExitKind::Requested, "restart_only"))?;
            if !service.up(port, 30) {
                return Err("o servidor nao respondeu depois de reiniciar".into());
            }
            if let Some(before) = before {
                if service.server_pid(topology, port) == Some(before) {
                    return Err(format!(
                        "o servidor nao reiniciou: o processo na porta e o mesmo de antes (pid {before})"
                    ));
                }
            }
            let _ = std::fs::remove_dir_all(service.root.join("frontend/.dist-velho"));
            Ok(())
        })();
        let outcome = match result {
            Ok(()) => service
                .state()
                .finish(json!({"fase":"pronto","ok":true,"texto":"Reiniciado"})),
            Err(error) => {
                let error = format!("RuntimeError: {error}");
                service.state().finish(json!({"fase":"pronto","ok":false,"erro":error,"reinicio_erro":error,"voltou":false}))
            }
        };
        outcome
    }
}

#[cfg(test)]
mod stop_intent_tests {
    use super::*;

    #[test]
    fn step_failure_is_recorded_like_the_package_engine() {
        let dir = tempfile::tempdir().unwrap();
        let service = Service::new(dir.path().join("home"), dir.path().join("repo"), dir.path().join("claude"), Default::default());
        std::fs::create_dir_all(&service.state_dir).unwrap();
        let error = crate::update::UpdateError::StepFailed { id: "2026-11-30-x".into(), exit: "code_1", detail: "Passo x: saiu com 1".into() };
        assert_eq!(service.step_error(&error), "Passo x: saiu com 1");
        let state = service.state().read();
        let field = |key: &str| state.get(key).cloned();
        assert_eq!((field("passo_falhou"), field("passo_saida"), field("codigo")),
            (Some(json!("2026-11-30-x")), Some(json!("code_1")), Some(json!("update_step_failed"))));
    }

    /// Na mão o reinício só fica pedido: nada para, e a marca não é gravada.
    #[test]
    fn stop_intent_is_not_written_by_a_manual_restart() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let hangar = home.join(".hangar");
        crate::update::stop_intent::mark_this_process_running(&hangar, "agora");
        let service = Service::new(home, dir.path().join("repo"), dir.path().join("claude"), Default::default());
        std::fs::create_dir_all(&service.state_dir).unwrap();
        service.restart_service("manual", 8123, RestartIntent::new(ExitKind::Requested, "restart_only")).unwrap();
        assert_eq!(service.state().read()["reiniciar_manual"], json!(true));
        assert!(!hangar.join(crate::update::stop_intent::FILE).exists(), "na mão nada para");
    }

    /// O script do Windows preso depois de o backend subir não desfaz a versão: a saúde que vem depois
    /// decide. Preso antes disso, segue falha. O `powershell` é falso, no PATH.
    #[cfg(unix)]
    #[test]
    fn a_windows_restart_stuck_after_the_backend_came_up_is_left_to_the_health() {
        let sleep = String::from_utf8(std::process::Command::new("sh").args(["-c", "command -v sleep"]).output().unwrap().stdout).unwrap();
        for (line, up) in [("hangar-tarefa: hangar-backend tentativa=1 porta=sim estado=Running ms=10", true),
                           ("hangar-tarefa: hangar-backend tentativa=3 porta=nao estado=Ready ms=20000", false)] {
            let dir = tempfile::tempdir().unwrap();
            let (home, root, bin) = (dir.path().join("home"), dir.path().join("repo"), dir.path().join("bin"));
            std::fs::create_dir_all(&root).unwrap();
            std::fs::create_dir_all(&bin).unwrap();
            let source = dir.path().join("programa");
            std::fs::write(&source, format!("#!/bin/sh\necho '{line}'\nexec {} 30\n", sleep.trim())).unwrap();
            assert!(std::process::Command::new("install").arg("-m").arg("755").arg(&source).arg(bin.join("powershell")).status().unwrap().success());
            let environment = [("PATH".to_owned(), bin.display().to_string()), ("HOME".to_owned(), home.display().to_string())].into();
            let mut service = Service::new(home.clone(), root, dir.path().join("claude"), environment);
            service.windows_restart_seconds = 2;
            let restarted = service.restart_service("windows", 8123, RestartIntent::new(ExitKind::Update, "checkout"));
            assert_eq!(restarted.is_ok(), up, "{line}: {restarted:?}");
            let mut account = crate::accounts::environment::AccountEnvironment::from_map(service.environment.clone());
            account.home = home;
            let diary: String = crate::diag::diary_dir_in(&account).and_then(|dir| std::fs::read_dir(dir).ok())
                .map(|files| files.flatten().filter_map(|e| std::fs::read_to_string(e.path()).ok()).collect()).unwrap_or_default();
            assert_eq!(diary.contains("rust.update_restart_stuck"), up, "{line}: {diary}");
        }
    }

    /// Com serviço (systemd, Windows, launchd) a marca vai antes do reinício, com `de`/`para`; o
    /// reinício recusado com o servidor ainda de pé a apaga. Os programas do serviço são falsos, no PATH.
    #[cfg(unix)]
    #[test]
    fn stop_intent_is_written_by_every_service_restart() {
        for (topology, program, code) in [("systemd", "systemctl", 0), ("windows", "powershell", 0), ("launchd", "launchctl", 0), ("systemd", "systemctl", 1)] {
            let dir = tempfile::tempdir().unwrap();
            let (home, root, bin) = (dir.path().join("home"), dir.path().join("repo"), dir.path().join("bin"));
            let hangar = home.join(".hangar");
            std::fs::create_dir_all(&root).unwrap();
            std::fs::create_dir_all(&bin).unwrap();
            // `install` grava sem deixar descritor de escrita aberto neste processo: sem "text file busy".
            let source = dir.path().join("programa");
            std::fs::write(&source, format!("#!/bin/sh\nexit {code}\n")).unwrap();
            assert!(std::process::Command::new("install").arg("-m").arg("755").arg(&source).arg(bin.join(program)).status().unwrap().success());
            let pid = crate::update::stop_intent::mark_this_process_running(&hangar, "agora");
            let environment = [("PATH".to_owned(), bin.display().to_string()), ("HOME".to_owned(), home.display().to_string())].into();
            let service = Service::new(home, root, dir.path().join("claude"), environment);
            let intent = RestartIntent::new(ExitKind::Update, "checkout").between(Some("aaa"), Some("bbb"));
            let restarted = service.restart_service(topology, 8123, intent);
            let file = hangar.join(crate::update::stop_intent::FILE);
            if code != 0 {
                assert!(restarted.is_err());
                assert!(!file.exists(), "reinício recusado com o servidor ainda de pé");
                continue;
            }
            restarted.unwrap();
            let written: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            assert_eq!((written["tipo"].as_str(), written["causa"].as_str(), written["de"].as_str(), written["para"].as_str(), written["pid"].as_u64()),
                (Some("update"), Some("checkout"), Some("aaa"), Some("bbb"), Some(u64::from(pid))), "{topology}");
        }
    }
}
