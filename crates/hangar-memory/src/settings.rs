//! Opção exclusiva do dono. Consultar a beta desligada não cria o diretório da memória.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hangar_core::fs::{atomic_write, lock_file, read_replaced};
use hangar_dream::config::EFFORTS;
use serde::{Deserialize, Serialize};

use crate::Error;

const PENDING_RESET: &str = "sync-reset.pending";
const EFFORT_FILE: &str = "summary-effort.json";
/// O hook dos agentes confere se este arquivo existe antes de consultar o servidor.
pub const EACH_MESSAGE_FILE: &str = "each-message.json";

#[derive(Clone, Default, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SummaryMode {
    #[default]
    Manual,
    Session,
    Harness {
        provider: String,
    },
    Account {
        provider: String,
        account: String,
    },
    Api,
    DreamApi,
    #[serde(rename = "openrouter")]
    OpenRouter,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SummaryFallback {
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Clone, Default, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SemanticGrant {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub first_prompt: bool,
    pub profile: String,
    pub nonce: String,
}

// Fora do arquivo principal pelo mesmo motivo do `SemanticSettings`: a versão anterior recusaria o campo novo.
#[derive(Deserialize, Serialize)]
struct EffortSettings {
    /// O esforço vale para quem anotava quando foi escolhido.
    summary: SummaryMode,
    effort: String,
}

// A versão anterior recusa campos desconhecidos no arquivo principal. A concessão antiga por
// projeto, que arquivos antigos ainda trazem, é lida e ignorada: a escolha única das
// Configurações a substitui.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SemanticSettings {
    generation: u64,
    revision: u64,
    #[serde(default, skip_serializing)]
    projects: BTreeMap<String, serde::de::IgnoredAny>,
    /// Escolha única que vale para todo projeto e camada desta máquina.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    all: Option<SemanticGrant>,
}

#[derive(Clone, Default, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    #[serde(skip)]
    pub semantic_all: Option<SemanticGrant>,
    #[serde(skip)]
    pub semantic_revision: u64,
    /// Esforço de quem anota pelo Claude; `None` = o padrão do modelo.
    #[serde(skip)]
    pub summary_effort: Option<String>,
    /// Procurar notas a cada mensagem do dono, com a escolha delas na OpenRouter.
    #[serde(skip)]
    pub each_message: bool,
    pub enabled: bool,
    #[serde(default)]
    pub summary: SummaryMode,
    pub generation: u64,
    #[serde(default)]
    pub capture_since: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_destination: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_fallback: Option<SummaryFallback>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_dir: Option<String>,
}

impl Settings {
    /// A concessão de um projeto, derivada da escolha única com um nonce por projeto para que
    /// a suspensão de um envio incerto não pare os outros.
    /// As camadas Pessoal e Conhecimento ficam fora: a busca delas ainda é só por texto, e
    /// indexá-las pagaria vetores que nenhuma busca consulta.
    pub fn semantic_grant(&self, project: &str) -> Option<SemanticGrant> {
        if crate::layer::Layer::from_id(project).is_some() {
            return None;
        }
        let all = self.semantic_all.as_ref()?;
        let derived = crate::fingerprint(format!("{}\0{project}", all.nonce).as_bytes());
        Some(SemanticGrant {
            first_prompt: all.first_prompt,
            profile: all.profile.clone(),
            nonce: derived[..32].to_owned(),
        })
    }

    /// A escolha única: busca por significado ligada e, com ela, o envio do primeiro pedido.
    #[must_use]
    pub fn semantic_choice(&self) -> (bool, bool) {
        self.semantic_all
            .as_ref()
            .map_or((false, false), |grant| (true, grant.first_prompt))
    }
}

/// Pasta raiz onde ficam os acervos privados por projeto (`<storage_dir>/<project_id>` ou
/// `<memory_root>/private/<project_id>` por padrão).
///
/// # Errors
/// Retorna [Error::Unavailable] se a configuração estiver corrompida ou a pasta for symlink.
pub fn private_root(memory_root: &Path) -> Result<PathBuf, Error> {
    let settings = match read_replaced(&memory_root.join("settings.json")) {
        Ok(bytes) => serde_json::from_slice::<Settings>(&bytes).map_err(|_| Error::Unavailable)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(e) => return Err(e.into()),
    };
    let path = match settings.storage_dir.as_deref() {
        Some(raw) if !raw.trim().is_empty() => {
            let custom = PathBuf::from(raw);
            if !custom.is_absolute() || raw.contains('\0') {
                return Err(Error::Unavailable);
            }
            custom
        }
        _ => memory_root.join("private"),
    };
    if path.is_symlink() {
        return Err(Error::Unavailable);
    }
    Ok(path)
}

/// Caminho efetivo de armazenamento exibido ao dono na tela de configuração.
pub fn effective_storage_dir(hangar_dir: &Path, settings: &Settings) -> PathBuf {
    match settings.storage_dir.as_deref() {
        Some(raw) if !raw.trim().is_empty() => PathBuf::from(raw),
        _ => hangar_dir.join("memory").join("private"),
    }
}

/// Um arquivo inválido nunca ativa a memória no lançamento de um agente.
pub fn enabled(hangar_dir: &Path) -> bool {
    read(hangar_dir).is_ok_and(|s| s.enabled)
}

/// # Errors
/// Só a ausência do arquivo permite assumir o padrão desligado.
pub fn read(hangar_dir: &Path) -> Result<Settings, Error> {
    let root = hangar_dir.join("memory");
    match read_replaced(&root.join("settings.json")) {
        Ok(bytes) => {
            let mut state: Settings =
                serde_json::from_slice(&bytes).map_err(|_| Error::Unavailable)?;
            if state.enabled
                && let Some(semantic) = read_semantic(&root, state.generation)
            {
                state.semantic_all = semantic.all;
                state.semantic_revision = semantic.revision;
            }
            state.summary_effort = read_effort(&root, &state.summary);
            state.each_message = read_each_message(&root);
            Ok(state)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(e.into()),
    }
}

// A falha do arquivo opcional revoga os envios e mantém a memória local disponível.
fn read_semantic(root: &Path, generation: u64) -> Option<SemanticSettings> {
    let path = root.join("semantic.json");
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let state: SemanticSettings = serde_json::from_slice(&read_replaced(&path).ok()?).ok()?;
    if state.generation != generation || state.revision == 0 || !state.all.iter().all(valid_grant) {
        return None;
    }
    Some(state)
}

// Arquivo opcional: ilegível, vale o esforço padrão do modelo.
fn read_effort(root: &Path, summary: &SummaryMode) -> Option<String> {
    let saved: EffortSettings =
        serde_json::from_slice(&read_replaced(&root.join(EFFORT_FILE)).ok()?).ok()?;
    (saved.summary == *summary && EFFORTS.contains(&saved.effort.as_str())).then_some(saved.effort)
}

// Ausente ou ilegível é desligado: a escolha manda a mensagem do dono para fora.
fn read_each_message(root: &Path) -> bool {
    read_replaced(&root.join(EACH_MESSAGE_FILE)).is_ok_and(|data| serde_json::from_slice(&data).unwrap_or(false))
}

/// Liga ou desliga a busca a cada mensagem do dono.
///
/// # Errors
/// Falha ao gravar.
pub fn set_each_message(hangar_dir: &Path, on: bool) -> Result<Settings, Error> {
    let root = hangar_dir.join("memory");
    // A escolha de outra máquina pode chegar antes de a memória ser ligada aqui.
    create_private(&root)?;
    let _guard = lock_file(&root.join("access.lock"))?;
    if on {
        atomic_write(&root.join(EACH_MESSAGE_FILE), b"true")?;
    } else {
        remove_if_present(&root.join(EACH_MESSAGE_FILE))?;
    }
    read(hangar_dir)
}

/// Grava o esforço de quem anota agora; `None` volta ao padrão do modelo.
///
/// # Errors
/// Recusa um nível que o CLI não aceita ou uma gravação indisponível.
pub fn set_summary_effort(hangar_dir: &Path, effort: Option<&str>) -> Result<Settings, Error> {
    if effort.is_some_and(|e| !EFFORTS.contains(&e)) {
        return Err(Error::Invalid);
    }
    let root = hangar_dir.join("memory");
    let _guard = lock_file(&root.join("access.lock"))?;
    let state = read(hangar_dir)?;
    match effort {
        Some(effort) => {
            let data = serde_json::to_vec(&EffortSettings {
                summary: state.summary,
                effort: effort.to_owned(),
            })
            .map_err(|_| Error::Invalid)?;
            atomic_write(&root.join(EFFORT_FILE), &data)?;
        }
        None => remove_if_present(&root.join(EFFORT_FILE))?,
    }
    read(hangar_dir)
}

fn valid_grant(grant: &SemanticGrant) -> bool {
    grant.profile == crate::semantic::PROFILE
        && grant.nonce.len() == 32
        && grant.nonce.bytes().all(|b| b.is_ascii_hexdigit())
}

fn valid_project(project: &str) -> bool {
    project.len() == 64 && project.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Desligar e religar invalida os trabalhos iniciados na geração anterior.
pub fn set(hangar_dir: &Path, value: bool) -> Result<Settings, Error> {
    configure(hangar_dir, value, None)
}

/// Impede que o Sonho grave no destino antigo durante a mudança de modo.
///
/// # Errors
/// Retorna erro se não conseguir abrir a trava da instalação.
pub fn dream_guard(hangar_dir: &Path) -> Result<std::fs::File, Error> {
    std::fs::create_dir_all(hangar_dir)?;
    Ok(lock_file(&hangar_dir.join("dream-write.lock"))?)
}

/// Mudar o destino de resumos também cancela o trabalho preparado na configuração anterior.
///
/// # Errors
/// Recusa uma conta ambígua ou uma configuração que não possa ser gravada.
pub fn configure(
    hangar_dir: &Path,
    value: bool,
    summary: Option<SummaryMode>,
) -> Result<Settings, Error> {
    update(hangar_dir, value, summary, None)
}

/// O destino autorizado faz parte da geração de captura.
///
/// # Errors
/// Recusa API sem identidade do destino ou configuração inválida.
pub fn update(
    hangar_dir: &Path,
    value: bool,
    summary: Option<SummaryMode>,
    destination: Option<String>,
) -> Result<Settings, Error> {
    update_with_storage(hangar_dir, value, summary, destination, None)
}

/// Atualiza a configuração da Memória Beta incluindo opcionalmente a pasta base das memórias.
/// `storage_dir = Some(None)` restaura o caminho padrão (`<hangar_dir>/memory/private`).
///
/// # Errors
/// Recusa caminho relativo, symlink, diretório ilegível ou configuração inválida.
pub fn update_with_storage(
    hangar_dir: &Path,
    value: bool,
    summary: Option<SummaryMode>,
    destination: Option<String>,
    storage_dir: Option<Option<String>>,
) -> Result<Settings, Error> {
    update_config(
        hangar_dir,
        value,
        summary,
        None,
        None,
        None,
        destination,
        storage_dir,
    )
}

/// Atualiza a configuração completa da Memória Beta (estado, destino de resumos, modelo explícito,
/// plano B por harness local e pasta base das memórias).
/// `default_on_enable` é usado apenas ao ligar a memória pela primeira vez quando ainda está em
/// `Manual` e `summary` foi omitido, evitando deixar a captura desligada quando já existe API pronta.
///
/// # Errors
/// Recusa conta inválida, modelo inválido, caminho relativo/symlink ou conflito de estado.
#[allow(clippy::too_many_arguments)]
pub fn update_config(
    hangar_dir: &Path,
    value: bool,
    summary: Option<SummaryMode>,
    default_on_enable: Option<SummaryMode>,
    summary_model: Option<Option<String>>,
    summary_fallback: Option<Option<SummaryFallback>>,
    destination: Option<String>,
    storage_dir: Option<Option<String>>,
) -> Result<Settings, Error> {
    match &summary {
        Some(SummaryMode::Account { provider, account })
            if !matches!(provider.as_str(), "claude" | "codex")
                || !hangar_core::ids::valid_config_name(account) =>
        {
            return Err(Error::Invalid);
        }
        Some(SummaryMode::Harness { provider })
            if !matches!(provider.as_str(), "claude" | "codex") =>
        {
            return Err(Error::Invalid);
        }
        _ => {}
    }
    let sanitize_model = |raw: &str| -> Result<Option<String>, Error> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Ok(None)
        } else if trimmed.len() > 128 || !trimmed.bytes().all(|b| b.is_ascii_graphic()) {
            Err(Error::Invalid)
        } else {
            Ok(Some(trimmed.to_owned()))
        }
    };
    let validated_model = match summary_model {
        None => None,
        Some(None) => Some(None),
        Some(Some(raw)) => Some(sanitize_model(&raw)?),
    };
    let validated_fallback = match summary_fallback {
        None => None,
        Some(None) => Some(None),
        Some(Some(fb)) => {
            let provider = fb.provider.trim().to_ascii_lowercase();
            if provider.is_empty() {
                Some(None)
            } else if !matches!(provider.as_str(), "claude" | "codex") {
                return Err(Error::Invalid);
            } else {
                let model = match fb.model {
                    Some(m) => sanitize_model(&m)?,
                    None => None,
                };
                Some(Some(SummaryFallback { provider, model }))
            }
        }
    };
    let requested_storage = match storage_dir {
        None => None,
        Some(None) => Some(None),
        Some(Some(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Some(None)
            } else {
                if trimmed.contains('\0') || trimmed.len() > 1024 {
                    return Err(Error::Invalid);
                }
                let path = PathBuf::from(trimmed);
                if !path.is_absolute() || path.is_symlink() {
                    return Err(Error::Invalid);
                }
                if let Ok(meta) = std::fs::symlink_metadata(&path)
                    && (!meta.is_dir() || meta.is_symlink())
                {
                    return Err(Error::Invalid);
                }
                Some(Some(path))
            }
        }
    };
    let root = hangar_dir.join("memory");
    let _dream = dream_guard(hangar_dir)?;
    if root.is_symlink() {
        return Err(Error::Unavailable);
    }
    create_private(&root)?;
    let _guard = lock_file(&root.join("access.lock"))?;
    let mut settings = read(hangar_dir)?;
    let has_summary = summary.is_some();
    // O resumo, o modelo, o plano B e a pasta refletem o estado que a tela leu antes da edição.
    let edits_config = has_summary
        || validated_model.is_some()
        || validated_fallback.is_some()
        || requested_storage.is_some();
    if edits_config && settings.enabled != value {
        return Err(Error::Conflict);
    }
    // Ligar a beta não consente com uma API trocada durante a pausa.
    let (mode, destination) = match summary {
        Some(SummaryMode::Api) => (SummaryMode::Api, Some(destination.ok_or(Error::Invalid)?)),
        Some(mode) => (mode, None),
        // Nunca ligada nem com resumo escolhido: Manual ainda não foi uma escolha. Salvar a pasta
        // ou o modelo com a Memória desligada não conta, e por isso a geração não serve aqui.
        None if value
            && !settings.enabled
            && settings.capture_since == 0
            && settings.summary == SummaryMode::Manual
            && default_on_enable.is_some() =>
        {
            match default_on_enable.unwrap() {
                SummaryMode::Api => (SummaryMode::Api, Some(destination.ok_or(Error::Invalid)?)),
                other => (other, None),
            }
        }
        // Só ao religar: editar a pasta ou o modelo com a API fora do ar não desfaz a escolha, e
        // o envio confere o destino antes de mandar.
        None if value
            && !settings.enabled
            && settings.summary == SummaryMode::Api
            && (destination.is_none() || destination != settings.api_destination) =>
        {
            (SummaryMode::Manual, None)
        }
        None => (settings.summary.clone(), settings.api_destination.clone()),
    };
    // A pasta só nasce depois que o estado e o modo foram aceitos.
    let validated_storage = match requested_storage {
        None => None,
        Some(None) => Some(None),
        Some(Some(path)) => Some(Some(create_storage_dir(hangar_dir, &path)?)),
    };
    let mode_changed = mode != settings.summary;
    let destination_changed = destination != settings.api_destination;
    // Ao trocar de provedor ou de API sem informar modelo, limpa o modelo anterior para usar o padrão do novo.
    let next_model = match validated_model {
        Some(updated) => updated,
        None if mode_changed || destination_changed => None,
        None => settings.summary_model.clone(),
    };
    let next_fallback = match validated_fallback {
        Some(updated) => updated,
        None => settings.summary_fallback.clone(),
    };
    let next_storage = match validated_storage {
        Some(updated) => updated,
        None => settings.storage_dir.clone(),
    };
    let storage_changed = next_storage != settings.storage_dir;
    let model_changed = next_model != settings.summary_model;
    let fallback_changed = next_fallback != settings.summary_fallback;
    if settings.enabled != value
        || mode_changed
        || destination_changed
        || model_changed
        || fallback_changed
        || storage_changed
    {
        // Repetir o mesmo resumidor (ao trocar só o modelo) não descarta o que ainda não foi resumido.
        let restart_capture = settings.enabled != value
            || (has_summary
                && (mode_changed || destination_changed || settings.capture_since == 0));
        settings.summary = mode;
        settings.api_destination = destination;
        settings.summary_model = next_model;
        settings.summary_fallback = next_fallback;
        settings.storage_dir = next_storage;
        if restart_capture {
            settings.capture_since = chrono::Utc::now()
                .timestamp()
                .try_into()
                .map_err(|_| Error::Unavailable)?;
        }
        if !value {
            settings.semantic_all = None;
            settings.semantic_revision = 0;
        }
        let toggled = settings.enabled != value;
        settings.enabled = value;
        // Trocar a pasta também invalida o lote preparado na pasta anterior.
        settings.generation = settings
            .generation
            .checked_add(1)
            .ok_or(Error::Unavailable)?;
        // Se o arquivo principal foi restaurado, não alcance por acaso a geração
        // de uma autorização órfã.
        if value
            && settings.semantic_revision == 0
            && read_semantic(&root, settings.generation).is_some()
        {
            settings.generation = settings
                .generation
                .checked_add(1)
                .ok_or(Error::Unavailable)?;
        }
        let data = serde_json::to_vec(&settings).map_err(|_| Error::Unavailable)?;
        if toggled {
            if value {
                reset_sync(&root)?;
            } else {
                // O desligamento pode chegar ao disco antes de a limpeza terminar.
                atomic_write(&root.join(PENDING_RESET), b"")?;
            }
        }
        atomic_write(&root.join("settings.json"), &data)?;
        // Publicar a geração primeiro faz uma interrupção invalidar o aceite antigo.
        if settings.semantic_revision != 0 {
            write_semantic(&root, &settings)?;
        }
    }
    if !value && root.join(PENDING_RESET).try_exists()? {
        reset_sync(&root)?;
    }
    // O esforço é de quem anota: com outro escolhido, o lido no começo não vale mais.
    settings.summary_effort = read_effort(&root, &settings.summary);
    Ok(settings)
}

/// Pasta que só o dono abre.
fn create_private(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(path)
}

fn create_storage_dir(hangar_dir: &Path, path: &Path) -> Result<String, Error> {
    // Recusa antes de criar, para a recusa não deixar pastas vazias para trás.
    if reserved_area(hangar_dir, &planned_path(path)?)? {
        return Err(Error::Invalid);
    }
    create_private(path)?;
    if path.is_symlink() {
        return Err(Error::Invalid);
    }
    let canonical = path.canonicalize().map_err(|_| Error::Invalid)?;
    if reserved_area(hangar_dir, &canonical)? {
        return Err(Error::Invalid);
    }
    // Abrir um projeto lista a pasta, e listar não prova que dá para gravar nela.
    std::fs::read_dir(&canonical).map_err(|_| Error::Invalid)?;
    let probe = canonical.join(format!(".hangar-write-{}", hangar_core::ids::random_hex(8)));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .map_err(|_| Error::Invalid)?;
    std::fs::remove_file(&probe)?;
    Ok(canonical.to_str().ok_or(Error::Invalid)?.to_owned())
}

// Desligar a Memória apaga estas pastas; nelas, ou num pai onde um projeto pegaria o mesmo
// nome, as notas sumiriam junto.
fn reserved_area(hangar_dir: &Path, candidate: &Path) -> Result<bool, Error> {
    let hangar = hangar_dir.canonicalize()?;
    let root = hangar.join("memory");
    Ok(candidate == hangar.as_path()
        || candidate == root.as_path()
        || candidate.starts_with(root.join("depot"))
        || candidate.starts_with(hangar.join("memory-approvals")))
}

// Caminho real que a pasta terá: o ancestral existente resolvido mais os nomes que faltam.
fn planned_path(path: &Path) -> Result<PathBuf, Error> {
    let mut existing = path;
    let mut missing = Vec::new();
    while !existing.try_exists()? {
        missing.push(existing.file_name().ok_or(Error::Invalid)?);
        existing = existing.parent().ok_or(Error::Invalid)?;
    }
    let mut planned = existing.canonicalize().map_err(|_| Error::Invalid)?;
    for name in missing.iter().rev() {
        planned.push(name);
    }
    Ok(planned)
}

// Trocar o resumidor interrompe a rodada, mas só desligar a beta desfaz os vínculos.
fn reset_sync(root: &Path) -> Result<(), Error> {
    remove_if_present(&root.join("sync.json"))?;
    let approvals = root
        .parent()
        .ok_or(Error::Unavailable)?
        .join("memory-approvals");
    for dir in [root.join("depot"), approvals] {
        if dir.is_symlink() {
            return Err(Error::Unavailable);
        }
        if dir.try_exists()? {
            if !dir.is_dir() {
                return Err(Error::Unavailable);
            }
            std::fs::remove_dir_all(dir)?;
        }
    }
    remove_if_present(&root.join(PENDING_RESET))
}

/// Apaga o arquivo; o que já não existe conta como apagado.
///
/// # Errors
/// As demais falhas do disco.
pub fn remove_if_present(file: &Path) -> Result<(), Error> {
    match std::fs::remove_file(file) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Liga ou desliga a busca por significado em todos os projetos de uma vez.
/// Chamar sob a trava de [with_enabled].
///
/// # Errors
/// Recusa beta desligada ou gravação indisponível.
pub fn set_semantic_all(hangar_dir: &Path, enable: bool, first_prompt: bool) -> Result<(), Error> {
    let mut state = read(hangar_dir)?;
    if !state.enabled {
        return Err(Error::Disabled);
    }
    let current = state.semantic_all.as_ref().map(|grant| grant.first_prompt);
    if current == enable.then_some(first_prompt) {
        return Ok(());
    }
    state.semantic_all = enable.then(|| SemanticGrant {
        first_prompt,
        profile: crate::semantic::PROFILE.to_owned(),
        // Só o primeiro pedido mudou: o nonce fica, e um lote sem recibo continua suspenso.
        nonce: state
            .semantic_all
            .take()
            .map_or_else(|| hangar_core::ids::random_hex(16), |grant| grant.nonce),
    });
    state.semantic_revision = state
        .semantic_revision
        .checked_add(1)
        .ok_or(Error::Unavailable)?;
    write_semantic(&hangar_dir.join("memory"), &state)
}

/// Apaga as permissões antigas por projeto que o `semantic.json` da versão anterior ainda traz:
/// elas voltariam a valer se o dono voltasse à versão anterior, sem nova escolha.
///
/// # Errors
/// Gravação indisponível.
pub fn forget_legacy_grants(hangar_dir: &Path) -> Result<(), Error> {
    let state = read(hangar_dir)?;
    if !state.enabled {
        return Ok(());
    }
    with_enabled(hangar_dir, state.generation, |root| {
        let mut state = read(hangar_dir)?;
        if !read_semantic(root, state.generation).is_some_and(|file| !file.projects.is_empty()) {
            return Ok(());
        }
        state.semantic_revision = state
            .semantic_revision
            .checked_add(1)
            .ok_or(Error::Unavailable)?;
        write_semantic(root, &state)
    })
}

fn write_semantic(root: &Path, settings: &Settings) -> Result<(), Error> {
    let path = root.join("semantic.json");
    if path.is_symlink() {
        return Err(Error::Unavailable);
    }
    let data = serde_json::to_vec(&SemanticSettings {
        generation: settings.generation,
        revision: settings.semantic_revision,
        projects: BTreeMap::new(),
        all: settings.semantic_all.clone(),
    })
    .map_err(|_| Error::Invalid)?;
    Ok(atomic_write(&path, &data)?)
}

/// Mantém a escolha estável entre resolver o projeto e acessar o armazenamento.
/// O chamador faz operações de rede e inferência fora desta seção crítica.
///
/// # Errors
/// Recusa trabalho de uma ativação anterior ou sem configuração válida.
pub fn with_enabled<T>(
    hangar_dir: &Path,
    generation: u64,
    action: impl FnOnce(&Path) -> Result<T, Error>,
) -> Result<T, Error> {
    let root = hangar_dir.join("memory");
    if !root.try_exists()? {
        return Err(Error::Disabled);
    }
    let _guard = lock_file(&root.join("access.lock"))?;
    let current = read(hangar_dir)?;
    if !current.enabled || current.generation != generation {
        return Err(Error::Disabled);
    }
    action(&root)
}

fn pause_path(root: &Path, project: &str) -> Result<std::path::PathBuf, Error> {
    if !valid_project(project) {
        return Err(Error::Invalid);
    }
    let dir = root.join("capture");
    if dir.is_symlink() || dir.join(project).is_symlink() {
        return Err(Error::Unavailable);
    }
    Ok(dir.join(project))
}

/// Instante de retomada em segundos. Uma pausa ou metadado ilegível veda o histórico inteiro.
pub fn resume_since(root: &Path, project: &str) -> u64 {
    let Ok(path) = pause_path(root, project) else {
        return u64::MAX;
    };
    match read_replaced(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or(u64::MAX),
        Err(_) => u64::MAX,
    }
}

/// A pausa não interfere na consulta às notas já gravadas.
pub fn paused(root: &Path, project: &str) -> bool {
    resume_since(root, project) == u64::MAX
}

/// Guarda o limite da pausa sob a mesma trava do acesso às notas.
///
/// # Errors
/// Recusa identidade inválida e falha de persistência.
pub fn pause(root: &Path, project: &str, value: bool) -> Result<(), Error> {
    let path = pause_path(root, project)?;
    if paused(root, project) == value {
        return Ok(());
    }
    let since = if value {
        u64::MAX
    } else {
        chrono::Utc::now()
            .timestamp()
            .try_into()
            .map_err(|_| Error::Unavailable)?
    };
    std::fs::create_dir_all(root.join("capture"))?;
    atomic_write(&path, since.to_string().as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabling_again_resumes_a_partial_sync_reset_without_enabling_memory() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let root = home.join("memory");
        let depot = root.join("depot");
        let approvals = home.join("memory-approvals");
        let note = root.join("private/nota.md");
        set(home, true).unwrap();
        std::fs::create_dir(&approvals).unwrap();
        std::fs::create_dir(root.join("private")).unwrap();
        std::fs::write(&note, "Manter a nota local.").unwrap();
        std::fs::write(root.join("sync.json"), b"{}").unwrap();
        std::fs::write(&depot, "obstáculo").unwrap();
        configure(home, true, Some(SummaryMode::Session)).unwrap();
        assert!(root.join("sync.json").is_file());
        assert!(set(home, false).is_err());
        let stopped = read(home).unwrap();
        assert!(!stopped.enabled);
        assert!(!root.join("sync.json").exists());
        assert!(approvals.is_dir());

        std::fs::remove_file(&depot).unwrap();
        std::fs::create_dir(&depot).unwrap();
        std::fs::write(depot.join("lote"), b"lote").unwrap();
        assert_eq!(set(home, false).unwrap(), stopped);
        assert!(!depot.exists());
        assert!(!approvals.exists());
        assert_eq!(
            std::fs::read_to_string(&note).unwrap(),
            "Manter a nota local."
        );
        std::fs::create_dir(&approvals).unwrap();
        assert_eq!(set(home, false).unwrap(), stopped);
        assert!(approvals.is_dir());
    }

    #[test]
    fn settings_keep_the_previous_format_and_carry_consent_to_a_new_summary() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let project = crate::fingerprint(b"repo");
        let first = set(dir, true).unwrap();
        let path = dir.join("memory/settings.json");
        let original = std::fs::read(&path).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&original).unwrap(),
            serde_json::json!({
                "enabled": true, "summary": "manual", "generation": first.generation,
                "capture_since": first.capture_since
            })
        );
        assert!(!dir.join("memory/semantic.json").exists());
        with_enabled(dir, first.generation, |_| {
            set_semantic_all(dir, true, false)
        })
        .unwrap();
        let before = read(dir).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let next = configure(dir, true, Some(SummaryMode::Session)).unwrap();
        assert_ne!(next.generation, first.generation);
        assert_eq!(next.semantic_all, before.semantic_all);
        assert_eq!(next.semantic_revision, before.semantic_revision);
        assert_eq!(next, read(dir).unwrap());
        with_enabled(dir, next.generation, |_| {
            set_semantic_all(dir, false, false)
        })
        .unwrap();
        let revoked = read(dir).unwrap();
        assert!(revoked.semantic_revision > before.semantic_revision);
        assert!(revoked.semantic_grant(&project).is_none());
    }

    #[test]
    fn settings_ignore_invalid_consent_and_a_legacy_off_on_cycle() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let first = set(dir, true).unwrap();
        with_enabled(dir, first.generation, |_| {
            set_semantic_all(dir, true, false)
        })
        .unwrap();
        let path = dir.join("memory/semantic.json");
        assert!(path.is_file());
        let valid = std::fs::read(&path).unwrap();
        let mut invalid: serde_json::Value = serde_json::from_slice(&valid).unwrap();
        invalid["all"]["nonce"] = serde_json::json!("");
        for bytes in [b"{".to_vec(), serde_json::to_vec(&invalid).unwrap()] {
            std::fs::write(&path, bytes).unwrap();
            assert_eq!(read(dir).unwrap(), first);
            assert!(with_enabled(dir, first.generation, |_| Ok(())).is_ok());
        }
        std::fs::remove_file(&path).unwrap();
        assert_eq!(read(dir).unwrap(), first);
        std::fs::write(&path, valid).unwrap();
        for (enabled, generation) in [(false, first.generation + 1), (true, first.generation + 2)] {
            let legacy = serde_json::json!({"enabled":enabled,"generation":generation});
            std::fs::write(dir.join("memory/settings.json"), legacy.to_string()).unwrap();
            let current = read(dir).unwrap();
            assert_eq!(current.enabled, enabled);
            assert!(current.semantic_all.is_none());
        }
    }

    #[test]
    fn changing_only_the_first_prompt_keeps_the_grant_of_a_suspended_batch() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let on = set(dir, true).unwrap();
        let project = crate::fingerprint(b"repo");
        for first_prompt in [false, true] {
            with_enabled(dir, on.generation, |_| {
                set_semantic_all(dir, true, first_prompt)
            })
            .unwrap();
        }
        let after = read(dir).unwrap().semantic_grant(&project).unwrap();
        assert!(after.first_prompt);
        with_enabled(dir, on.generation, |_| set_semantic_all(dir, true, false)).unwrap();
        assert_eq!(
            read(dir).unwrap().semantic_grant(&project).unwrap().nonce,
            after.nonce
        );
    }

    #[test]
    fn the_old_project_grants_kept_for_the_previous_version_are_removed() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let on = set(dir, true).unwrap();
        let path = dir.join("memory/semantic.json");
        let project = crate::fingerprint(b"repo");
        let legacy = serde_json::json!({
            "generation": on.generation,
            "revision": 1,
            "projects": {project: {"profile": crate::semantic::PROFILE, "nonce": "0".repeat(32)}},
        });
        std::fs::write(&path, legacy.to_string()).unwrap();
        assert_eq!(read(dir).unwrap().semantic_choice(), (false, false));
        forget_legacy_grants(dir).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(saved.get("projects").is_none());
        assert!(read(dir).unwrap().semantic_revision > 1);
    }

    #[test]
    fn the_layers_stay_out_of_the_meaning_search() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let on = set(dir, true).unwrap();
        with_enabled(dir, on.generation, |_| set_semantic_all(dir, true, false)).unwrap();
        let current = read(dir).unwrap();
        assert!(
            current
                .semantic_grant(&crate::fingerprint(b"repo"))
                .is_some()
        );
        for layer in crate::layer::Layer::EXTRA {
            assert!(current.semantic_grant(&layer.id().unwrap()).is_none());
        }
    }

    #[test]
    fn memory_embedding_grants_require_consent_after_a_restart_of_the_beta() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let id = crate::fingerprint(b"repo");
        let state = set(dir, true).unwrap();
        let enable = || {
            with_enabled(dir, state.generation, |_| {
                set_semantic_all(dir, true, false)?;
                read(dir)
            })
        };
        let activated = enable().unwrap();
        assert_eq!(state.generation, activated.generation);
        assert_eq!(activated, read(dir).unwrap());
        let first = activated.semantic_grant(&id).unwrap();
        with_enabled(dir, state.generation, |_| {
            set_semantic_all(dir, false, false)
        })
        .unwrap();
        assert!(read(dir).unwrap().semantic_grant(&id).is_none());
        let second = enable().unwrap();
        assert_ne!(first, second.semantic_grant(&id).unwrap());
        let updated = configure(dir, true, Some(SummaryMode::Session)).unwrap();
        assert_eq!(updated.semantic_all, second.semantic_all);
        set(dir, false).unwrap();
        assert!(set(dir, true).unwrap().semantic_grant(&id).is_none());
    }

    #[test]
    fn one_choice_turns_on_meaning_search_for_every_project_with_its_own_nonce() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let (first, second) = (crate::fingerprint(b"repo"), crate::fingerprint(b"outro"));
        let state = set(dir, true).unwrap();
        assert!(read(dir).unwrap().semantic_grant(&first).is_none());
        with_enabled(dir, state.generation, |_| {
            set_semantic_all(dir, true, false)
        })
        .unwrap();
        let on = read(dir).unwrap();
        let (a, b) = (
            on.semantic_grant(&first).unwrap(),
            on.semantic_grant(&second).unwrap(),
        );
        assert_eq!(a.profile, crate::semantic::PROFILE);
        // Cada projeto tem o próprio nonce: uma suspensão num não para os outros.
        assert_ne!(a.nonce, b.nonce);
        assert_eq!(read(dir).unwrap().semantic_grant(&first), Some(a));
        with_enabled(dir, state.generation, |_| {
            set_semantic_all(dir, false, false)
        })
        .unwrap();
        let off = read(dir).unwrap();
        assert!(off.semantic_grant(&first).is_none() && off.semantic_grant(&second).is_none());
    }

    #[test]
    fn memory_toggle_does_not_authorize_a_different_api() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let api = Some("primeira".to_owned());
        let changed = Some("outra".to_owned());
        set(home, true).unwrap();
        update(home, true, Some(SummaryMode::Api), api.clone()).unwrap();
        assert_eq!(
            update(home, false, None, changed.clone())
                .unwrap()
                .api_destination,
            api
        );
        assert_eq!(
            update(home, true, None, changed.clone()).unwrap().summary,
            SummaryMode::Manual
        );
        assert_eq!(
            update(home, true, Some(SummaryMode::Api), changed.clone())
                .unwrap()
                .api_destination,
            changed
        );
    }

    #[test]
    fn editing_the_folder_keeps_an_api_that_is_offline() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join(".hangar");
        let api = Some("ditado".to_owned());
        set(&home, true).unwrap();
        update(&home, true, Some(SummaryMode::Api), api.clone()).unwrap();
        let folder = temp.path().join("memorias").to_string_lossy().into_owned();
        let saved = update_with_storage(&home, true, None, None, Some(Some(folder))).unwrap();
        assert!(saved.storage_dir.is_some());
        assert_eq!(saved.summary, SummaryMode::Api);
        assert_eq!(saved.api_destination, api);
    }

    #[test]
    fn a_model_edit_keeps_the_capture_start_and_a_new_api_drops_the_old_model() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        set(home, true).unwrap();
        update(home, true, Some(SummaryMode::Api), Some("a".into())).unwrap();
        // Recua o início da captura para notar se a edição o reinicia.
        let path = home.join("memory/settings.json");
        let mut raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        raw["capture_since"] = serde_json::json!(5);
        std::fs::write(&path, raw.to_string()).unwrap();
        let edited = update_config(
            home,
            true,
            Some(SummaryMode::Api),
            None,
            Some(Some("modelo-a".into())),
            None,
            Some("a".into()),
            None,
        )
        .unwrap();
        assert_eq!(edited.capture_since, 5);
        assert_eq!(edited.summary_model.as_deref(), Some("modelo-a"));
        let other = update(home, true, Some(SummaryMode::Api), Some("b".into())).unwrap();
        assert!(other.capture_since > 5);
        assert_eq!(other.summary_model, None);
    }

    #[test]
    fn the_search_on_each_message_starts_off_and_stays_out_of_the_main_file() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        set_each_message(home, true).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(home.join("memory")).unwrap().permissions().mode() & 0o777, 0o700);
        }
        assert!(!read(home).unwrap().enabled);
        set_each_message(home, false).unwrap();
        assert!(!set(home, true).unwrap().each_message);
        assert!(set_each_message(home, true).unwrap().each_message);
        assert!(!std::fs::read_to_string(home.join("memory/settings.json")).unwrap().contains("each_message"));
        assert!(!set_each_message(home, false).unwrap().each_message);
    }

    #[test]
    fn the_effort_stays_out_of_the_main_file_and_ends_with_its_writer() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        set(home, true).unwrap();
        let claude = SummaryMode::Harness {
            provider: "claude".into(),
        };
        configure(home, true, Some(claude.clone())).unwrap();
        assert!(matches!(set_summary_effort(home, Some("enorme")), Err(Error::Invalid)));
        let saved = set_summary_effort(home, Some("high")).unwrap();
        assert_eq!(saved.summary_effort.as_deref(), Some("high"));
        let main = std::fs::read_to_string(home.join("memory/settings.json")).unwrap();
        assert!(!main.contains("effort"));
        // Trocar só o modelo mantém o esforço; trocar quem anota, não.
        let model = update_config(home, true, None, None, Some(Some("opus".into())), None, None, None);
        assert_eq!(model.unwrap().summary_effort.as_deref(), Some("high"));
        let codex = SummaryMode::Harness {
            provider: "codex".into(),
        };
        assert_eq!(configure(home, true, Some(codex)).unwrap().summary_effort, None);
        assert_eq!(read(home).unwrap().summary_effort, None);
        configure(home, true, Some(claude)).unwrap();
        assert_eq!(set_summary_effort(home, None).unwrap().summary_effort, None);
    }

    #[cfg(unix)]
    #[test]
    fn storage_dir_must_be_listable() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let hangar_dir = temp.path().join(".hangar");
        set(&hangar_dir, true).unwrap();
        let blind = temp.path().join("cega");
        std::fs::create_dir(&blind).unwrap();
        std::fs::set_permissions(&blind, std::fs::Permissions::from_mode(0o300)).unwrap();
        // Quem roda como root lista qualquer pasta, e aí não há o que provar.
        let listable = std::fs::read_dir(&blind).is_ok();
        let path = blind.to_string_lossy().into_owned();
        let result = update_with_storage(&hangar_dir, true, None, None, Some(Some(path)));
        std::fs::set_permissions(&blind, std::fs::Permissions::from_mode(0o700)).unwrap();
        if !listable {
            assert!(matches!(result, Err(Error::Invalid)));
            assert!(read(&hangar_dir).unwrap().storage_dir.is_none());
        }
    }

    #[test]
    fn memory_generator_change_cannot_resume_another_clients_capture() {
        let temp = tempfile::tempdir().unwrap();
        set(temp.path(), true).unwrap();
        let stopped = set(temp.path(), false).unwrap();
        assert!(matches!(
            configure(temp.path(), true, Some(SummaryMode::Session)),
            Err(Error::Conflict)
        ));
        assert_eq!(read(temp.path()).unwrap(), stopped);
    }

    #[test]
    fn memory_generator_is_opt_in_and_respects_an_explicit_account() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let first = set(home, true).unwrap();
        assert_eq!(first.summary, SummaryMode::Manual);
        let mode = SummaryMode::Account {
            provider: "codex".into(),
            account: "pessoal".into(),
        };
        let chosen = configure(home, true, Some(mode.clone())).unwrap();
        assert_eq!(chosen.summary, mode);
        assert!(chosen.generation > first.generation);
        assert_eq!(set(home, false).unwrap().summary, mode);
        assert!(
            configure(
                home,
                true,
                Some(SummaryMode::Account {
                    provider: "codex".into(),
                    account: "../outra".into()
                })
            )
            .is_err()
        );
        assert!(!enabled(home));
    }

    #[test]
    fn default_summary_applies_only_to_the_first_activation() {
        let enable = |home: &Path| {
            update_config(
                home,
                true,
                None,
                Some(SummaryMode::OpenRouter),
                None,
                None,
                None,
                None,
            )
            .unwrap()
            .summary
        };
        let fresh = tempfile::tempdir().unwrap();
        assert_eq!(enable(fresh.path()), SummaryMode::OpenRouter);

        // Escolher a pasta antes de ligar não é escolher o resumo.
        let edited = tempfile::tempdir().unwrap();
        let folder = edited.path().join("memorias");
        update_with_storage(
            edited.path(),
            false,
            None,
            None,
            Some(Some(folder.to_string_lossy().into_owned())),
        )
        .unwrap();
        assert_eq!(enable(edited.path()), SummaryMode::OpenRouter);

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        set(home, true).unwrap();
        set(home, false).unwrap();
        assert_eq!(enable(home), SummaryMode::Manual);
    }

    #[test]
    fn storage_dir_cannot_live_where_disabling_the_memory_deletes() {
        let temp = tempfile::tempdir().unwrap();
        let hangar_dir = temp.path().join(".hangar");
        set(&hangar_dir, true).unwrap();
        for reserved in [
            hangar_dir.join("memory/depot/notas"),
            hangar_dir.join("memory-approvals"),
            hangar_dir.join("memory"),
        ] {
            assert!(matches!(
                update_with_storage(
                    &hangar_dir,
                    true,
                    None,
                    None,
                    Some(Some(reserved.to_string_lossy().into_owned())),
                ),
                Err(Error::Invalid)
            ));
        }
        assert!(read(&hangar_dir).unwrap().storage_dir.is_none());
    }

    #[test]
    fn memory_switch_retains_the_generation_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        assert!(!enabled(home));
        assert!(!home.join("memory").exists());
        let first = set(home, true).unwrap();
        assert!(enabled(home));
        assert_eq!(read(home).unwrap(), first);
        assert_eq!(set(home, true).unwrap(), first);
        set(home, false).unwrap();
        assert!(!enabled(home));
        let next = set(home, true).unwrap();
        assert!(next.generation > first.generation);
    }
    #[test]
    fn old_jobs_cannot_write_after_switching_off_and_on() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let first = set(home, true).unwrap();
        set(home, false).unwrap();
        let next = set(home, true).unwrap();
        assert!(matches!(
            with_enabled(home, first.generation, |_| Ok(())),
            Err(Error::Disabled)
        ));
        assert_eq!(with_enabled(home, next.generation, |_| Ok(42)).unwrap(), 42);
        std::fs::write(home.join("memory/settings.json"), b"{").unwrap();
        assert!(!enabled(home));
        assert!(with_enabled(home, next.generation, |_| Ok(())).is_err());
    }
}

#[cfg(test)]
mod pause_tests {
    use super::*;
    #[test]
    fn pause_only_applies_to_selected_project() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path();
        let alpha = crate::fingerprint(b"alpha");
        let beta = crate::fingerprint(b"beta");
        pause(path, &alpha, true).unwrap();
        assert!(paused(path, &alpha));
        assert!(!paused(path, &beta));
        assert!(pause(path, "../invalid", true).is_err());
        pause(path, &alpha, false).unwrap();
        assert!(!paused(path, &alpha));
        assert!(resume_since(path, &alpha) > 0);
    }

    #[test]
    fn custom_storage_dir_redirects_private_notes_and_validates_paths() {
        let temp = tempfile::tempdir().unwrap();
        let hangar_dir = temp.path().join(".hangar");
        let custom = temp.path().join("minhas-memorias");
        let repo = temp.path().join("projeto");
        std::fs::create_dir_all(&repo).unwrap();

        // Caminho relativo é recusado.
        assert!(matches!(
            update_with_storage(&hangar_dir, true, None, None, Some(Some("relativo".into()))),
            Err(Error::Invalid)
        ));

        // A pasta só muda com o estado que a tela leu: ligada.
        set(&hangar_dir, true).unwrap();

        // Caminho absoluto cria e passa a armazenar as notas nele.
        let cfg = update_with_storage(
            &hangar_dir,
            true,
            None,
            None,
            Some(Some(custom.to_string_lossy().into_owned())),
        )
        .unwrap();
        assert!(cfg.storage_dir.is_some());

        // A troca de pasta invalida o trabalho preparado na geração anterior.
        let other = temp.path().join("outra-pasta");
        let moved = update_with_storage(
            &hangar_dir,
            true,
            None,
            None,
            Some(Some(other.to_string_lossy().into_owned())),
        )
        .unwrap();
        assert!(moved.generation > cfg.generation);
        assert!(matches!(
            with_enabled(&hangar_dir, cfg.generation, |_| Ok(())),
            Err(Error::Disabled)
        ));
        let cfg = update_with_storage(
            &hangar_dir,
            true,
            None,
            None,
            Some(Some(custom.to_string_lossy().into_owned())),
        )
        .unwrap();

        // Um conflito de estado é recusado sem criar a pasta pedida nem desligar a memória.
        let refused = temp.path().join("recusada");
        assert!(matches!(
            update_with_storage(
                &hangar_dir,
                false,
                None,
                None,
                Some(Some(refused.to_string_lossy().into_owned())),
            ),
            Err(Error::Conflict)
        ));
        assert!(!refused.exists());
        assert!(matches!(
            update_config(
                &hangar_dir,
                false,
                None,
                None,
                Some(Some("haiku".into())),
                None,
                None,
                None,
            ),
            Err(Error::Conflict)
        ));
        assert!(read(&hangar_dir).unwrap().enabled);
        let saved = crate::access::in_project(&hangar_dir, cfg.generation, &repo, |store| {
            assert!(store.path().starts_with(custom.canonicalize().unwrap()));
            store.save(crate::store::Draft {
                title: "Na pasta nova".into(),
                body: "Conteúdo fora do padrão.".into(),
                ..Default::default()
            })
        })
        .unwrap();
        assert_eq!(saved.revision, 1);

        // Limpar storage_dir volta para o padrão `<hangar_dir>/memory/private`.
        let reset =
            update_with_storage(&hangar_dir, true, None, None, Some(Some(String::new()))).unwrap();
        assert!(reset.storage_dir.is_none());
        assert_eq!(
            effective_storage_dir(&hangar_dir, &reset),
            hangar_dir.join("memory/private")
        );
    }
}
