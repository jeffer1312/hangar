//! Assistente de instalação (spec `2026-10-06-instalador-grafico-design.md`): a entrada que acha o Hangar deste computador e
//! as etapas que o instalam pelos scripts de sempre no modo `--app`. Só Linux e Windows; no macOS o app segue no cartão
//! de endereço + token.
use super::*;

mod account_step;
pub(crate) mod agent;
mod app_copy;
mod askpass;
mod codes;
mod entry;
mod failure;
mod flow;
mod folders_step;
mod local;
mod marks;
mod phone;
mod precheck;
mod repo;
mod report;
pub(crate) mod run;
mod screens;
pub(crate) mod system;
mod tail;
mod welcome;
mod wizard;

pub(super) use welcome::Door;
pub(super) use wizard::SetupWizard;
pub(crate) use app_copy::target as installed_app_target;
pub(crate) use report::{Secrets, scrub};

/// O `CP_AUTH_TOKEN` da instalação desta máquina, para esconder o valor mesmo sem rótulo. Roda `systemctl`/PowerShell e
/// lê o `.env`: só fora da janela.
pub(crate) fn local_token() -> Option<String> { local::find_install().and_then(|install| install.token) }

/// Porta e `CP_AUTH_TOKEN` da instalação desta máquina: vincula a recuperação automática de 401 à porta local certa,
/// nunca a um túnel loopback apontando para outro servidor.
pub(crate) fn local_install_token() -> Option<(u16, String)> {
    let install = local::find_install()?;
    Some((install.port, install.token?))
}

/// O Hangar deste computador, perguntado ao sistema.
pub(super) enum LocalServer {
    /// Responde com o token do `.env`.
    Ready { address: String, token: String },
    /// Está aqui, mas não respondeu ou recusou o token.
    Unreachable,
    Missing,
}

pub(super) async fn local_server() -> LocalServer {
    let install = tokio::task::spawn_blocking(local::find_install).await.ok().flatten();
    match local::probe(install).await {
        local::Found::Ready { address, token, .. } => LocalServer::Ready { address, token },
        local::Found::NeedsToken { .. } | local::Found::Silent { install: Some(_) } => LocalServer::Unreachable,
        local::Found::Silent { install: None } => LocalServer::Missing,
    }
}

/// O assistente existe onde há script de instalação com modo `--app`.
pub(super) fn supported() -> bool { cfg!(any(target_os = "linux", target_os = "windows")) }

/// De onde o assistente foi aberto: a entrada já sabe a pasta; o menu procura de novo; reabrir retoma o que estava rodando.
pub(super) enum Origin {
    Entry(Option<local::LocalInstall>),
    Menu,
    Resume(run::SetupState),
}

/// O cartão da entrada enquanto não há conexão salva (spec "Entrada").
pub(super) enum Entry {
    Probing,
    Found(local::Found),
}

/// O assistente que estava rodando quando o app fechou (`state.json`): reabrir o app retoma nele.
pub(super) fn saved_run() -> Option<run::SetupState> { if supported() { run::load_state() } else { None } }

/// Um conserto do agente ficou sem desfazer (o app caiu ou saiu enquanto desfazia): o assistente abre para devolver a
/// pasta e avisar. A anotação só sai depois de desfazer sem erro.
pub(super) fn interrupted_fix() -> bool { supported() && run::state_dir().is_some_and(|dir| repo::saved_at(&dir)) }

/// O app abriu o assistente sozinho ao iniciar: a recuperação de um conserto interrompido fica mais cautelosa (não desfaz
/// uma pasta que já seguiu em frente). Pelo menu, a pessoa pediu: desfaz como sempre.
static OPENED_AT_LAUNCH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn opening_at_launch() { OPENED_AT_LAUNCH.store(true, std::sync::atomic::Ordering::Relaxed); }

fn take_launch() -> bool { OPENED_AT_LAUNCH.swap(false, std::sync::atomic::Ordering::Relaxed) }

/// Só para provar telas: `HANGAR_SETUP_DEMO` abre o assistente ao iniciar.
pub(super) fn demo() -> bool { supported() && std::env::var_os("HANGAR_SETUP_DEMO").is_some() }
