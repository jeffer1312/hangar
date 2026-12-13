//! Plano de lançamento de Pi, omp e Kimi com terminal a partir do spec: o comando do agente, o `-e`
//! da sessão e a pasta pré-confiada do Kimi. Port dos ramos Pi/omp/Kimi de `registry.create` com os
//! `spawn_command`/`resume_command` dos adapters e `kimi_sessions.pretrust_cwd`.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use super::terminal::PaneSpec;
use super::{Account, AgentProvider, OpenError, PermissionMode, SessionSpec};

/// A conversa do pane: nova (o id que o Hangar escolheu), a retomada de uma que já existe, ou (só o Pi) a
/// cópia de um arquivo de outra pasta numa conversa com o id escolhido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conversation<'a> { New(&'a str), Resume(&'a str), Fork { from: &'a str, id: &'a str } }

pub struct AgentContext<'a> {
    pub home: &'a Path,
    /// Ambiente do servidor (`PI_CONFIG_DIR`, `PI_CODING_AGENT_DIR`, `KIMI_CODE_HOME`).
    pub server_env: &'a BTreeMap<String, String>,
    pub runtime_config: &'a Value,
    /// O envelope `bwrap … --` do só leitura.
    pub read_only: Option<&'a [String]>,
    pub windows: bool,
}

fn invalid_id() -> OpenError { OpenError::new(409, "erro_criacao_sessao", "session_id invalido").because("session_id_invalid") }

static UUID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\z").unwrap());
static KIMI_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\Asession_[0-9a-fA-F-]{36}\z").unwrap());

/// O id vai direto ao comando do shell: só a forma que o agente grava passa.
// ponytail: só o uuid com hífens (o dos nomes de arquivo); o `uuid.UUID` do Python aceitava chaves e `urn:`.
fn checked<'a>(provider: AgentProvider, id: &'a str) -> Result<&'a str, OpenError> {
    let ok = if provider == AgentProvider::Kimi { KIMI_ID.is_match(id) } else { UUID.is_match(id) };
    ok.then_some(id).ok_or_else(invalid_id)
}

pub use hangar_archive_resume::{kimi_home, omp_agent_dir};

fn mtime(path: &Path) -> std::time::SystemTime {
    path.metadata().and_then(|m| m.modified()).unwrap_or(std::time::SystemTime::UNIX_EPOCH)
}

fn newest(paths: impl Iterator<Item = PathBuf>) -> Option<PathBuf> { paths.filter(|p| p.is_file()).max_by_key(|p| mtime(p)) }

fn ending_in(dir: &Path, suffix: &str) -> impl Iterator<Item = PathBuf> {
    let suffix = suffix.to_owned();
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
        .filter(move |p| p.file_name().is_some_and(|n| n.to_string_lossy().ends_with(&suffix)))
}

/// `pi_sessions.transcript_path` do omp: o mais novo `*_<id>.jsonl` da pasta do cwd; senão em
/// qualquer pasta da raiz (o omp grava o principal em `sessions/-/`).
fn omp_transcript(sessions: &Path, cwd: &str, id: &str) -> Option<PathBuf> {
    let suffix = format!("_{id}.jsonl");
    newest(ending_in(&sessions.join(crate::list::discover_other::pi_cwd_slug(cwd)), &suffix)).or_else(|| {
        let dirs = std::fs::read_dir(sessions).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir());
        newest(dirs.flat_map(|d| ending_in(&d, &suffix).collect::<Vec<_>>()))
    })
}

/// `model_args.args_de` de Pi, omp, Kimi e Antigravity: `--model`, e o esforço em `--thinking` no Pi e no omp
/// e em `--effort` no `agy` (o Kimi não tem flag de esforço; a resolução já o recusou).
fn choice(spec: &SessionSpec) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(model) = spec.model.as_deref().filter(|m| !m.is_empty()) { out.extend(["--model".into(), model.into()]); }
    let flag = if spec.provider == AgentProvider::Antigravity { "--effort" } else { "--thinking" };
    if let Some(effort) = spec.effort.as_deref().filter(|e| !e.is_empty()) { out.extend([flag.into(), effort.into()]); }
    out
}

/// O pane do agente. O omp retomado precisa do transcript no disco (retoma por caminho).
pub fn pane(spec: &SessionSpec, conversation: Conversation, ctx: &AgentContext) -> Result<PaneSpec, OpenError> {
    let id = match conversation {
        Conversation::New(id) => id,
        Conversation::Resume(id) | Conversation::Fork { id, .. } => checked(spec.provider, id)?,
    };
    let profile = match &spec.account { Account::Omp { profile, .. } => Some(profile.as_str()), _ => None };
    let mut command: Vec<String> = match (spec.provider, conversation) {
        // O Pi não retoma conversa gravada noutra pasta: `--fork` a copia para o cwd daqui com o id escolhido.
        (AgentProvider::Pi, Conversation::Fork { from, .. }) => {
            if !Path::new(from).is_absolute() {
                return Err(OpenError::new(409, "erro_criacao_sessao", "arquivo da conversa do fork inválido").because("resume_transcript_missing"));
            }
            vec!["pi".into(), "--fork".into(), from.into(), "--session-id".into(), id.into()]
        }
        // `pi --session-id` retoma quando o id já existe ("creating it if missing").
        (AgentProvider::Pi, _) => vec!["pi".into(), "--session-id".into(), id.into()],
        (AgentProvider::Omp, Conversation::New(_)) => {
            let sessions = omp_agent_dir(ctx.home, ctx.server_env, profile).join("sessions");
            let stamp = chrono::Utc::now().format("%Y-%m-%dT%H-%M-%S-%3fZ");
            let target = sessions.join(crate::list::discover_other::pi_cwd_slug(&spec.cwd)).join(format!("{stamp}_{id}.jsonl"));
            vec!["omp".into(), "--session".into(), target.to_string_lossy().into_owned()]
        }
        (AgentProvider::Omp, Conversation::Resume(_)) => {
            let sessions = omp_agent_dir(ctx.home, ctx.server_env, profile).join("sessions");
            let found = omp_transcript(&sessions, &spec.cwd, id)
                .ok_or_else(|| OpenError::new(409, "erro_criacao_sessao", "transcript do omp nao encontrado para retomar").because("resume_transcript_missing"))?;
            vec!["omp".into(), "-r".into(), found.to_string_lossy().into_owned()]
        }
        // O Kimi não aceita id escolhido: o da conversa nova nasce no 1º prompt e chega pelo bilhete do hook.
        (AgentProvider::Kimi, Conversation::New(_)) => vec!["kimi".into()],
        (AgentProvider::Kimi, Conversation::Resume(_)) => vec!["kimi".into(), "--session".into(), id.into()],
        // O `agy` também não aceita id escolhido: a conversa nova chega pelo bilhete do hook.
        (AgentProvider::Antigravity, Conversation::New(_)) => vec!["agy".into()],
        (AgentProvider::Antigravity, Conversation::Resume(_)) => vec!["agy".into(), "--conversation".into(), id.into()],
        (other, _) => return Err(OpenError::new(500, "erro_criacao_sessao", format!("{} não abre por este plano", other.name())).because("provider_not_here")),
    };
    command.extend(choice(spec));
    if spec.provider == AgentProvider::Kimi && matches!(conversation, Conversation::New(_)) {
        match spec.permission_mode {
            Some(PermissionMode::Yolo) => command.push("--yolo".into()),
            Some(PermissionMode::Auto) => command.push("--auto".into()),
            None => {}
            Some(_) => return Err(OpenError::new(409, "erro_permissao_invalida", "modo de abertura do Kimi inválido")),
        }
    }
    let agy_env = (spec.provider == AgentProvider::Antigravity)
        .then(|| hangar_antigravity::env::process_env(&agy_account(&spec.account), ctx.server_env.keys().cloned()));
    if let Some(agy) = &agy_env {
        command.extend(agy_mode_args(spec.permission_mode));
        // `env -u` tira do pane o que o servidor tmux herdou (Windows fora, por ora).
        command = agy.command(ctx.windows, command);
    }
    if let Some(prefix) = ctx.read_only {
        command = super::terminal::sandboxed(prefix, &command, ctx.windows);
    }
    let proxy = hangar_jev_aux_usage::ProxyAccess::from_env(|key| ctx.server_env.get(key).cloned());
    let mut env = super::claude::jev_pairs(spec.jev, ctx.runtime_config, proxy.as_ref());
    env.push(("HANGAR_CLAUDE_SETTINGS".into(), String::new()));
    if matches!(spec.provider, AgentProvider::Pi | AgentProvider::Omp | AgentProvider::Antigravity)
        && hangar_memory::settings::enabled(&ctx.home.join(".hangar"))
    {
        env.push((hangar_terminal_launch::MEMORY_BETA_ENV.into(), "1".into()));
    }
    // Por `-e`, como o resto da sessão: o pane recebe no Windows também, e o Pi aberto
    // pelo app ganha a reserva do bilhete que só o omp tinha.
    if !matches!(spec.provider, AgentProvider::Kimi | AgentProvider::Antigravity) { env.push(("CP_PI_SESSION".into(), id.into())); }
    if let Some(agy) = agy_env { env.extend(agy.set); }
    if let Some(profile) = profile { env.push(("OMP_PROFILE".into(), profile.into())); }
    Ok(PaneSpec { name: spec.name.clone(), cwd: spec.cwd.clone(), provider: spec.provider, key: spec.key.clone(), env,
        config_dir: spec.account.config_dir().map(str::to_owned), command })
}

/// O prompt inicial de Pi, omp e Kimi vai à fila durável do nome (`PromptQueue`, que entrega
/// quando o agente fica pronto), carimbado antes da conversa existir. Grava antes do pane: depois
/// dele o Python já pode estar drenando o arquivo.
pub fn queue_initial_prompt(claude_base: &Path, name: &str, text: &str, now: f64) -> std::io::Result<PathBuf> {
    let path = crate::locate::queue_path(claude_base, name);
    let row = json!({"id": crate::mods::state::random_hex(16), "text": text, "ts": now, "delivered": false, "pre_transcript": true});
    std::fs::create_dir_all(path.parent().unwrap())?;
    crate::runtime::queue::atomic_write(&path, format!("{row}\n").as_bytes())?;
    Ok(path)
}

/// A conta do `agy` que a sessão usa.
pub fn agy_account(account: &Account) -> hangar_antigravity::Account {
    match account {
        Account::Antigravity { gemini_home: Some(dir) } => hangar_antigravity::Account::extra(PathBuf::from(dir)),
        _ => hangar_antigravity::Account::default(),
    }
}

/// Modo de permissão do Hangar nas flags do `agy`; sem escolha (ou `manual`) ele abre no padrão dele.
pub fn agy_mode_args(mode: Option<PermissionMode>) -> Vec<String> {
    let flags: &[&str] = match mode {
        Some(PermissionMode::AcceptEdits) => &["--mode", "accept-edits"],
        Some(PermissionMode::Auto) => &["--mode", "auto"],
        Some(PermissionMode::Plan) => &["--mode", "plan"],
        Some(PermissionMode::BypassPermissions) => &["--dangerously-skip-permissions"],
        _ => &[],
    };
    flags.iter().map(|f| (*f).to_owned()).collect()
}

/// Sem a pasta em `trustedWorkspaces` o `agy` nasce preso no "Do you trust the contents of this project?", e sem
/// o hook de estado no `hooks.json` da conta a lista não acha a conversa do pane. As liberações do recado e
/// as regras globais (`AGENTS.md`) vão junto. Falha só vai ao log.
pub fn agy_pretrust(home: &Path, env: &BTreeMap<String, String>, account: &Account, cwd: &str) {
    let account = agy_account(account);
    let path = account.settings_path(home);
    if let Err(error) = hangar_antigravity::settings::trust_workspace(&path, Path::new(cwd)) {
        tracing::warn!(file = %path.display(), %error, "pré-confiar a pasta no Antigravity falhou; o diálogo aparece na sessão");
    }
    if let Err(error) = hangar_antigravity::settings::allow(&path, &hangar_antigravity::settings::HANGAR_RULES) {
        tracing::warn!(file = %path.display(), %error, "liberação do recado no Antigravity não gravada; o agy pede aprovação");
    }
    let hooks = account.hooks_path(home);
    if let Err(error) = crate::harness_setup::agy_hooks::install(home, &hooks) {
        tracing::warn!(file = %hooks.display(), %error, "hook do Antigravity não gravado; a sessão abre sem ligar a conversa");
    }
    if account.is_default() {
        let mut accounts_env = crate::accounts::environment::AccountEnvironment::from_map(env.clone());
        accounts_env.home = home.to_owned();
        let version = crate::harness_setup::agy_hooks::installed_version(&accounts_env);
        if let Err(error) = crate::harness_setup::agy_hooks::status_line(home, &account, version) {
            tracing::warn!(file = %path.display(), %error, "statusline do Antigravity não gravada; a cota da conta não atualiza");
        }
    }
    crate::harness_setup::persona::sync_agy(home);
}

/// Versão não bloqueante para caminhos assíncronos (evita prender o executor no `agy --version`).
pub async fn agy_pretrust_async(home: &Path, env: &BTreeMap<String, String>, account: &Account, cwd: &str) {
    let (home, env, account, cwd) = (home.to_owned(), env.clone(), account.clone(), cwd.to_owned());
    if let Err(error) = tokio::task::spawn_blocking(move || agy_pretrust(&home, &env, &account, &cwd)).await {
        tracing::warn!(%error, "pré-confiar a pasta no Antigravity foi interrompido");
    }
}

/// `kimi_sessions.pretrust_cwd`: sem o `workspace-trust` a TUI nasce presa no "Trust this folder?".
/// Já confiada não reescreve; falha só vai ao log.
pub fn kimi_pretrust(kimi_home: &Path, cwd: &str, now_ms: u64) {
    let file = kimi_home.join("workspace-trust").join(crate::list::discover_other::kimi_workdir_key(cwd));
    if file.exists() { return; }
    let body = json!({"root": cwd, "trustedAt": now_ms}).to_string();
    if let Err(error) = std::fs::create_dir_all(file.parent().unwrap()).and_then(|()| crate::runtime::queue::atomic_write(&file, body.as_bytes())) {
        tracing::warn!(file = %file.display(), %error, "pré-confiar a pasta no Kimi falhou; o diálogo aparece na sessão");
    }
}

#[cfg(test)]
mod memory_tests {
    use super::*;

    #[test]
    fn memory_beta_other_harnesses_only_mark_supported_panes_when_enabled() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = AgentContext {
            home: temp.path(), server_env: &BTreeMap::new(), runtime_config: &json!({}),
            read_only: None, windows: false,
        };
        for enabled in [false, true] {
            hangar_memory::settings::set(&ctx.home.join(".hangar"), enabled).unwrap();
            for provider in ["pi", "omp", "antigravity", "kimi"] {
                let spec: SessionSpec = serde_json::from_value(json!({
                    "version":1, "key":"a".repeat(32), "name":"tema", "cwd":ctx.home,
                    "provider":provider, "surface":"terminal", "account":{"kind":"default"},
                    "account_source":"default", "jev":false, "read_only":false, "created_at":1.0,
                })).unwrap();
                let plan = pane(&spec, Conversation::New("id"), &ctx).unwrap();
                let active = plan.env.iter().any(|(key, v)| key == "HANGAR_MEMORY_BETA" && v == "1");
                assert_eq!(active, enabled && provider != "kimi", "{provider}");
            }
        }
    }
}
