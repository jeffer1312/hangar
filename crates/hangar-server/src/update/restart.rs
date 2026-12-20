//! Quem reinicia o servidor depois da troca, conforme a máquina o roda: unit do systemd, tarefas
//! agendadas do Windows ou à mão. A mesma regra do `_topologia`/`_reiniciar` do motor `git`.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::stop_intent::RestartIntent;
use super::{Restarter, StepRunner};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Topology {
    Systemd,
    Windows,
    Manual,
}

impl Topology {
    /// O nome que a tela lê em `pre_voo.topologia`.
    pub fn name(self) -> &'static str {
        match self {
            Topology::Systemd => "systemd",
            Topology::Windows => "windows",
            Topology::Manual => "manual",
        }
    }

    /// `windows` vem de fora para o teste. Fora do Windows, a unit do backend existir no systemd do
    /// usuário (pelo código de saída: barramento fora não vira "não existe").
    pub fn detect(runner: &dyn StepRunner, cwd: &Path, windows: bool) -> Topology {
        if windows { return Topology::Windows; }
        if unit_exists(runner, cwd, "hangar-backend.service") { Topology::Systemd } else { Topology::Manual }
    }
}

fn unit_exists(runner: &dyn StepRunner, cwd: &Path, unit: &str) -> bool {
    runner.run(&format!("systemctl --user list-unit-files {unit}"), cwd).code == Some(0)
}

pub struct SystemRestarter {
    pub topology: Topology,
    pub runner: Arc<dyn StepRunner + Send + Sync>,
    pub home: PathBuf,
    /// A porta do backend que as tarefas do Windows sobem.
    pub port: u16,
    /// Pasta do diário; as tentativas de início da tarefa vão para lá.
    pub diary_dir: Option<PathBuf>,
}

/// Uma linha por tentativa do `Start-HangarTask`. Início repetido que deu certo não vira falha nem
/// relatório: sem o diário, o Agendador descartando o pedido sumiria da medição.
fn task_attempts(output: &str) -> Vec<serde_json::Value> {
    output.lines().filter_map(|line| line.trim().strip_prefix("hangar-tarefa: ")).map(|attempt| serde_json::json!({
        "evento": "rust.update_task_start",
        "nivel": if backend_up(attempt) { "ok" } else { "aviso" },
        "detalhe": attempt,
    })).collect()
}

/// O `windows-tasks.ps1` não parou nada: o WMI não leu os processos do backend ou outra instalação ou
/// recuperação segura a trava.
const REFUSED_BEFORE_STOPPING: &str = "hangar-reinicio: recusado antes de parar";

/// A tentativa em que a porta do backend abriu.
fn backend_up(attempt: &str) -> bool { attempt.contains(" porta=sim ") }

/// A saída do `Restart-HangarTasks` já mostra o backend de pé.
pub(crate) fn backend_started(output: &str) -> bool {
    output.lines().any(|line| line.trim().strip_prefix("hangar-tarefa: hangar-backend ").is_some_and(backend_up))
}

impl SystemRestarter {
    /// O comando de reinício desta máquina; `None` na mão. `scripts`: a versão de onde vem o script do
    /// Windows, quando não é a do `current`.
    fn command(&self, scripts: Option<&Path>) -> Result<Option<String>, String> {
        Ok(Some(match self.topology {
            Topology::Manual => return Ok(None),
            // O backend por último: sem escopo próprio, o reinício dele leva quem pediu junto.
            Topology::Systemd => {
                let front = unit_exists(&*self.runner, &self.home, "hangar-frontend.service");
                format!("systemctl --user restart {}hangar-backend.service", if front { "hangar-frontend.service " } else { "" })
            }
            // O `windows-tasks.ps1` da versão para onde o `current` aponta agora (a troca já
            // aconteceu): derruba os processos das tarefas e as sobe de novo, sem o instalador. O
            // checkout pode trazer um script anterior ao servidor de pé, que não o reconheceria.
            Topology::Windows => {
                let current = crate::install_root::current(&self.home);
                let root = std::fs::canonicalize(&current).map(crate::list::links::without_verbatim)
                    .map_err(|e| format!("{} ilegível: {e}", current.display()))?;
                let helper = scripts.unwrap_or(root.as_path()).join("scripts").join("windows-tasks.ps1");
                // O PowerShell fecha a string em qualquer aspa simples tipográfica também.
                let quote = |p: &Path| p.display().to_string().chars()
                    .flat_map(|c| if matches!(c, '\'' | '‘' | '’' | '‚' | '‛') { vec![c, c] } else { vec![c] }).collect::<String>();
                format!("powershell -NoProfile -ExecutionPolicy Bypass -Command \"{}\"", guarded_ps(&format!(". '{}'; Restart-HangarTasks '{}' {} {}",
                    quote(&helper), quote(&root), self.port, front_port(&self.home, &root)?)))
            }
        }))
    }
}

/// O script de um `powershell -Command` que lê o código de saída. Erro de cmdlet dentro de um
/// `try`/`finally` do `windows-tasks.ps1` só encerra o comando e o `-Command` sai 0: sem o `exit 1`,
/// o aborto vira sucesso. A saída leva o erro com a linha que o lançou.
pub(crate) fn guarded_ps(script: &str) -> String {
    format!("try {{ {script} }} catch {{ Write-Output ($_ | Out-String); exit 1 }}")
}

/// `CP_FRONT_PORT` do `.env` dos dados do usuário; 0 sem a tarefa do front.
fn front_port(home: &Path, root: &Path) -> Result<u16, String> { Ok(env_port(home, root, "CP_FRONT_PORT")?.unwrap_or(0)) }

/// Uma porta (`CP_PORT`, `CP_FRONT_PORT`) do `.env` dos dados do usuário da instalação em `root`.
pub(crate) fn env_port(home: &Path, root: &Path, key: &str) -> Result<Option<u16>, String> {
    crate::user_data::env_port(home, Some(&root.join("backend")), key)
}

/// As últimas linhas da saída: o motivo da recusa (mutex ocupado, unit negada) vai ao estado.
fn tail(output: &str) -> String {
    let lines: Vec<&str> = output.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(6)..].join(" | ")
}

impl Restarter for SystemRestarter {
    /// Na mão nada para: uma marca ali explicaria a queda de outra coisa.
    async fn restart(&self, why: RestartIntent) -> Result<(), String> {
        let Some(command) = self.command(why.scripts.as_deref())? else { return Ok(()) };
        let intent = super::stop_intent::mark(&why, &super::Layout::new(&self.home).hangar);
        let restarted = self.run(command).await;
        intent.settle(&restarted);
        restarted
    }

    fn manual(&self) -> bool { self.topology == Topology::Manual }
}

impl SystemRestarter {
    async fn run(&self, command: String) -> Result<(), String> {
        let (runner, home) = (self.runner.clone(), self.home.clone());
        let run = tokio::task::spawn_blocking(move || runner.run(&command, &home)).await.map_err(|e| e.to_string())?;
        let mut attempts = task_attempts(&run.output);
        // Preso depois de o backend subir (o resto do script, o PowerShell saindo): desfazer derrubaria
        // uma versão de pé. Quem decide é a espera da saúde da versão nova.
        let stuck_up = run.code.is_none() && backend_started(&run.output);
        if stuck_up {
            // O diário pode não gravar; o log fica como segunda prova do prazo que virou sucesso.
            tracing::warn!(linhas = run.output.lines().count(), "o reinício estourou o prazo depois de o backend subir; a saúde da versão nova decide");
            attempts.push(serde_json::json!({
                "evento": "rust.update_restart_stuck",
                "nivel": "aviso",
                "detalhe": format!("o reinício estourou o prazo depois de o backend subir; a saúde da versão nova decide ({} linhas de saída)", run.output.lines().count()),
            }));
        }
        if !attempts.is_empty() {
            let label = if stuck_up { "início da tarefa e reinício preso" } else { "início da tarefa" };
            let _ = crate::diag::record(self.diary_dir.clone(), attempts, label).await;
        }
        match run.code {
            Some(0) => Ok(()),
            _ if stuck_up => Ok(()),
            code if run.output.lines().any(|line| line.trim() == REFUSED_BEFORE_STOPPING) =>
                Err(format!("{}: o reinício saiu com {code:?}: {}", super::RESTART_UNTOUCHED, tail(&run.output))),
            code => Err(format!("o reinício saiu com {code:?}: {}", tail(&run.output))),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::update::StepRun;

    /// Responde por prefixo do comando e anota tudo o que rodou.
    struct Script {
        ran: Mutex<Vec<String>>,
        answer: Box<dyn Fn(&str) -> StepRun + Send + Sync>,
    }

    impl StepRunner for Script {
        fn run(&self, command: &str, _cwd: &Path) -> StepRun {
            self.ran.lock().unwrap().push(command.to_owned());
            (self.answer)(command)
        }
    }

    fn script(answer: impl Fn(&str) -> StepRun + Send + Sync + 'static) -> Arc<Script> {
        Arc::new(Script { ran: Mutex::default(), answer: Box::new(answer) })
    }

    fn code(code: i32, output: &str) -> StepRun { StepRun { code: Some(code), output: output.into() } }

    fn restarter(topology: Topology, runner: Arc<Script>, home: &Path) -> SystemRestarter {
        SystemRestarter { topology, runner, home: home.to_path_buf(), port: 8765, diary_dir: None }
    }

    fn why() -> RestartIntent { RestartIntent::new(hangar_api::status::ExitKind::Requested, "restart_only") }

    /// O reinício grava a marca de intenção com o servidor de pé, com `de`/`para` quando a intenção os
    /// traz, no systemd e no Windows; na mão, onde nada para, não grava; recusado com o servidor ainda
    /// de pé, a apaga.
    #[tokio::test]
    async fn update_restart_marks_the_stop_intent_only_when_it_stops_the_server() {
        let marked = || {
            let dir = tempfile::tempdir().unwrap();
            crate::update::stop_intent::mark_this_process_running(&dir.path().join(".hangar"), "agora");
            dir
        };
        let pid = u64::from(std::process::id());
        let file = |dir: &Path| dir.join(".hangar").join(crate::update::stop_intent::FILE);

        let read = |dir: &Path| serde_json::from_slice::<serde_json::Value>(&std::fs::read(file(dir)).unwrap()).unwrap();

        let dir = marked();
        restarter(Topology::Systemd, script(|_| code(0, "")), dir.path()).restart(why()).await.unwrap();
        let written = read(dir.path());
        assert_eq!((written["tipo"].as_str(), written["causa"].as_str(), written["pid"].as_u64()), (Some("requested"), Some("restart_only"), Some(pid)));
        assert!(written.get("de").is_none() && written.get("para").is_none(), "{written}");

        let dir = marked();
        let update = RestartIntent::new(hangar_api::status::ExitKind::Update, "package").between(Some("0.1.0.10"), Some("0.1.0.11"));
        restarter(Topology::Systemd, script(|_| code(0, "")), dir.path()).restart(update).await.unwrap();
        let written = read(dir.path());
        assert_eq!((written["tipo"].as_str(), written["causa"].as_str(), written["de"].as_str(), written["para"].as_str()),
            (Some("update"), Some("package"), Some("0.1.0.10"), Some("0.1.0.11")));

        let dir = marked();
        restarter(Topology::Manual, script(|_| code(0, "")), dir.path()).restart(why()).await.unwrap();
        assert!(!file(dir.path()).exists(), "na mão nada para");

        let (dir, _root) = windows_home("0.1.0.11");
        crate::update::stop_intent::mark_this_process_running(&dir.path().join(".hangar"), "agora");
        restarter(Topology::Windows, script(|_| code(0, "")), dir.path()).restart(why()).await.unwrap();
        assert_eq!(read(dir.path())["causa"].as_str(), Some("restart_only"), "as tarefas do Windows também derrubam o servidor");

        let dir = marked();
        let refused = script(|c| code(if c.contains("restart") { 1 } else { 0 }, "Access denied"));
        restarter(Topology::Systemd, refused, dir.path()).restart(why()).await.unwrap_err();
        assert!(!file(dir.path()).exists(), "reinício recusado com o servidor ainda de pé");
    }

    #[test]
    fn update_topology_is_windows_systemd_or_manual() {
        let dir = tempfile::tempdir().unwrap();
        let unit = script(|c| code(if c == "systemctl --user list-unit-files hangar-backend.service" { 0 } else { 1 }, ""));
        assert_eq!(Topology::detect(&*unit, dir.path(), false), Topology::Systemd);
        assert_eq!(Topology::detect(&*unit, dir.path(), true), Topology::Windows);
        assert_eq!(Topology::detect(&*script(|_| code(127, "systemctl: not found")), dir.path(), false), Topology::Manual);
        assert_eq!([Topology::Systemd, Topology::Windows, Topology::Manual].map(Topology::name), ["systemd", "windows", "manual"]);
    }

    #[tokio::test]
    async fn update_systemd_restart_takes_the_frontend_first_when_it_exists() {
        let dir = tempfile::tempdir().unwrap();
        let both = script(|_| code(0, ""));
        restarter(Topology::Systemd, both.clone(), dir.path()).restart(why()).await.unwrap();
        assert_eq!(both.ran.lock().unwrap().last().unwrap(), "systemctl --user restart hangar-frontend.service hangar-backend.service");

        let backend = script(|c| code(if c.contains("list-unit-files hangar-frontend") { 1 } else { 0 }, ""));
        restarter(Topology::Systemd, backend.clone(), dir.path()).restart(why()).await.unwrap();
        assert_eq!(backend.ran.lock().unwrap().last().unwrap(), "systemctl --user restart hangar-backend.service");

        let refused = script(|c| if c.contains("restart") { code(1, "Failed to restart hangar-backend.service: Access denied") } else { code(1, "") });
        let error = restarter(Topology::Systemd, refused, dir.path()).restart(why()).await.unwrap_err();
        assert!(error.contains("Access denied"), "{error}");
    }

    /// `~/.hangar/current` para a versão nova, com `CP_FRONT_PORT` no `.env` dos dados do usuário.
    fn windows_home(name: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let version = dir.path().join(".hangar/versions").join(name);
        std::fs::create_dir_all(&version).unwrap();
        crate::update::swap(&crate::update::Layout::new(dir.path()), &version).unwrap();
        let config = dir.path().join(".hangar/config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join(".env"), "CP_AUTH_TOKEN=x\nCP_FRONT_PORT=5173\n").unwrap();
        let real = crate::list::links::without_verbatim(std::fs::canonicalize(&version).unwrap());
        (dir, real)
    }

    #[tokio::test]
    async fn update_windows_restart_runs_the_tasks_helper_of_the_new_root() {
        let (dir, root) = windows_home("0.1.0.11");
        let runner = script(|_| code(0, ""));
        restarter(Topology::Windows, runner.clone(), dir.path()).restart(why()).await.unwrap();
        let helper = root.join("scripts").join("windows-tasks.ps1");
        assert_eq!(runner.ran.lock().unwrap().as_slice(), [format!(
            "powershell -NoProfile -ExecutionPolicy Bypass -Command \"try {{ . '{}'; Restart-HangarTasks '{}' 8765 5173 }} catch {{ Write-Output ($_ | Out-String); exit 1 }}\"",
            helper.display(), root.display())]);
    }

    /// O `current` já no checkout, cujo script pode ser anterior ao servidor de pé: quem o derruba é o
    /// script da versão pedida, e as tarefas sobem do `current`.
    #[tokio::test]
    async fn update_windows_restart_runs_the_tasks_helper_of_the_requested_version() {
        let (dir, version) = windows_home("0.1.0.13065");
        let checkout = dir.path().join("hangar");
        std::fs::create_dir_all(&checkout).unwrap();
        crate::update::swap(&crate::update::Layout::new(dir.path()), &checkout).unwrap();
        let checkout = crate::list::links::without_verbatim(std::fs::canonicalize(&checkout).unwrap());
        let runner = script(|_| code(0, ""));
        restarter(Topology::Windows, runner.clone(), dir.path()).restart(why().with_scripts(Some(version.clone()))).await.unwrap();
        let helper = version.join("scripts").join("windows-tasks.ps1");
        assert_eq!(runner.ran.lock().unwrap().as_slice(), [format!(
            "powershell -NoProfile -ExecutionPolicy Bypass -Command \"try {{ . '{}'; Restart-HangarTasks '{}' 8765 5173 }} catch {{ Write-Output ($_ | Out-String); exit 1 }}\"",
            helper.display(), checkout.display())]);
    }

    #[tokio::test]
    async fn update_windows_restart_keeps_each_start_attempt_in_the_diary() {
        let (dir, _root) = windows_home("0.1.0.11");
        let diary = dir.path().join("diario");
        let output = "hangar-tarefa: hangar-backend tentativa=1 porta=nao estado=Ready ms=2100\nhangar-tarefa: hangar-backend tentativa=2 porta=sim estado=Running ms=3400\n";
        let mut restarter = restarter(Topology::Windows, script(move |_| code(0, output)), dir.path());
        restarter.diary_dir = Some(diary.clone());
        restarter.restart(why()).await.unwrap();
        let lines: String = std::fs::read_dir(&diary).unwrap().flatten().map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
        let levels: Vec<String> = lines.lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["nivel"].as_str().unwrap().to_owned()).collect();
        assert_eq!(levels, ["aviso", "ok"], "{lines}");
        assert!(lines.contains("tentativa=2"), "{lines}");
    }

    /// Recusa antes de parar qualquer processo (a linha fixa do `windows-tasks.ps1`) sai com o começo que a
    /// volta reconhece; outra falha, mesmo citando o WMI, não.
    #[tokio::test]
    async fn update_windows_restart_refused_before_stopping_says_so() {
        let (dir, _root) = windows_home("0.1.0.11");
        let refused = "hangar-reinicio: recusado antes de parar\nWMI nao respondeu em 2 tentativa(s) de 30 s; nenhuma instancia sera encerrada ou iniciada\n";
        let error = restarter(Topology::Windows, script(move |_| code(1, refused)), dir.path()).restart(why()).await.unwrap_err();
        assert!(error.starts_with(crate::update::RESTART_UNTOUCHED), "{error}");
        let other = "AVISO: hangar-frontend nao reiniciou: WMI nao respondeu em 1 tentativa(s) de 30 s\nPorta 8765 ainda ocupada\n";
        let error = restarter(Topology::Windows, script(move |_| code(1, other)), dir.path()).restart(why()).await.unwrap_err();
        assert!(!error.starts_with(crate::update::RESTART_UNTOUCHED), "{error}");
    }

    /// O script ficou preso depois de o backend subir: o prazo estourado não desfaz a versão nova, a saúde
    /// dela decide. Sem a linha do backend de pé, o prazo estourado continua falha.
    #[tokio::test]
    async fn update_windows_restart_past_the_deadline_with_the_backend_up_leaves_it_to_the_health() {
        let (dir, _root) = windows_home("0.1.0.11");
        let diary = dir.path().join("diario");
        let up = "hangar-tarefa: hangar-backend tentativa=1 porta=sim estado=Running ms=1754\n";
        let runner = script(move |_| StepRun { code: None, output: up.into() });
        let mut stuck = restarter(Topology::Windows, runner.clone(), dir.path());
        stuck.diary_dir = Some(diary.clone());
        stuck.restart(why()).await.unwrap();
        let lines: String = std::fs::read_dir(&diary).unwrap().flatten().map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
        assert!(lines.contains("rust.update_restart_stuck"), "{lines}");
        assert_eq!(runner.ran.lock().unwrap().len(), 1, "só o script de reinício");

        for output in ["hangar-tarefa: hangar-backend tentativa=3 porta=nao estado=Ready ms=20000\n",
                       "hangar-tarefa: hangar-frontend tentativa=1 porta=sim estado=Running ms=900\n"] {
            let error = restarter(Topology::Windows, script(move |_| StepRun { code: None, output: output.into() }), dir.path())
                .restart(why()).await.unwrap_err();
            assert!(error.contains("saiu com None"), "{output}: {error}");
        }
    }

    #[tokio::test]
    async fn update_windows_restart_reads_the_front_port_like_the_env_and_refuses_a_bad_one() {
        let (dir, _root) = windows_home("0.1.0.11");
        let env = dir.path().join(".hangar/config/.env");
        std::fs::write(&env, "CP_FRONT_PORT='5174'  # o front\n").unwrap();
        let runner = script(|_| code(0, ""));
        restarter(Topology::Windows, runner.clone(), dir.path()).restart(why()).await.unwrap();
        assert!(runner.ran.lock().unwrap()[0].contains(" 8765 5174 } catch "), "{:?}", runner.ran.lock().unwrap());

        std::fs::write(&env, "CP_FRONT_PORT=cinco\n").unwrap();
        let runner = script(|_| code(0, ""));
        let error = restarter(Topology::Windows, runner.clone(), dir.path()).restart(why()).await.unwrap_err();
        assert!(error.contains("CP_FRONT_PORT"), "{error}");
        assert!(runner.ran.lock().unwrap().is_empty(), "porta ilegível não vira 0 calada");
    }

    #[tokio::test]
    async fn update_windows_restart_quotes_the_path_and_reports_the_refusal() {
        let (dir, root) = windows_home("0.1.0.11");
        // Toda aspa simples que o PowerShell reconhece (' ‘ ’ ‚ ‛) dobra dentro da string dele.
        let odd = root.parent().unwrap().join("o'v ’x‘y‚z‛");
        std::fs::rename(&root, &odd).unwrap();
        crate::update::swap(&crate::update::Layout::new(dir.path()), &odd).unwrap();
        let refused = script(|_| code(1, "Instalacao ou recuperacao em andamento; tente de novo em instantes"));
        let error = restarter(Topology::Windows, refused.clone(), dir.path()).restart(why()).await.unwrap_err();
        assert!(error.contains("Instalacao ou recuperacao em andamento"), "{error}");
        assert!(refused.ran.lock().unwrap()[0].contains("o''v ’’x‘‘y‚‚z‛‛"), "{:?}", refused.ran.lock().unwrap());
    }

    #[tokio::test]
    async fn update_manual_restart_runs_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let runner = script(|_| code(0, ""));
        let manual = restarter(Topology::Manual, runner.clone(), dir.path());
        assert!(manual.manual());
        manual.restart(why()).await.unwrap();
        assert!(runner.ran.lock().unwrap().is_empty());
        assert!(!restarter(Topology::Systemd, runner, dir.path()).manual());
    }
}
