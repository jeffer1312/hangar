//! Migração única de uma máquina do motor `git` para o pacote por versão, com volta.
//!
//!   hangar-server migrate-package [--dry-run] [--undo] [--checkout <pasta>]
//!
//! Pacote (baixa o primeiro, do canal da branch), salvo quem instalou com `--dev`: esse fica no modo
//! desenvolvedor (o `current` aponta para o próprio checkout, nada é baixado). Para o backend, copia os dados do
//! usuário para `~/.hangar/config/`, cria o `current`, regrava o serviço, os hooks do Kimi e do
//! Codex, os atalhos e os apontadores, sobe e prova. Falha antes da prova desfaz tudo e sobe o
//! backend de antes. `--undo` reaponta tudo para o checkout, que nunca é apagado.
//!
//! Cada efeito vai para o registro (`~/.hangar/migration.partial.json`, depois `migration.json`)
//! com o que a volta precisa, e é a mesma volta na falha e no `--undo`.
//! Saída: 0 feito ou nada a fazer, 1 falhou (máquina como estava), 2 uso errado.
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::ExitCode;
use std::time::Duration;

use base64::Engine;
use hangar_package::Manifest;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::stop_intent::RestartIntent;
use super::{HealthProbe, Layout, Reading, Release, Settings, StepRunner, UpdateError, UpdateLock};

pub const MARKER: &str = "migration.json";
/// O passo de `docs/atualizacoes` que roda esta migração: ela para o backend antes de o motor `git`
/// registrá-lo, então quem o registra é ela, ao terminar.
pub const STEP_ID: &str = "2026-10-24-pacote-por-versao";
pub(super) const PARTIAL: &str = "migration.partial.json";
/// Dados do usuário, em `backend/` antes e em `~/.hangar/config/` depois.
const DATA: [&str; 4] = [".env", "peers.json", "projects.json", "launchers"];
/// Pastas com links para o checkout que passam a apontar para o `current` (Linux).
const LINK_DIRS: [&str; 7] = [".local/bin", ".claude/skills", ".claude/agents", ".pi/agent/extensions", ".omp/agent/extensions",
    ".pi/agent/skills-bridge", ".kimi-code/skills-bridge"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode { Package, Developer, NotMigrated }

/// Marca que o `bootstrap.sh --dev` grava em `~/.hangar`: quem instalou pelo git pediu o modo desenvolvedor.
pub const DEV_REQUESTED: &str = "dev-requested";

/// O que decide o modo e o canal.
#[derive(Debug, Clone, Default)]
pub struct Facts { pub branch: String, pub dev_requested: bool }

/// Pacote sempre; o modo desenvolvedor é escolha da pessoa (o interruptor da tela, ou o `--dev` da
/// instalação). O checkout fica no disco como está, com edição ou não.
pub fn decide(f: &Facts) -> (Mode, Option<String>) {
    if f.dev_requested { (Mode::Developer, Some("a instalação foi feita com --dev".to_owned())) } else { (Mode::Package, None) }
}

/// Canal do pacote: a `beta` baixa `package-beta`; a `main`, `package-latest`.
fn channel(f: &Facts) -> &'static str { if f.branch == "beta" { "beta" } else { "latest" } }

/// Para e sobe o backend desta máquina (unit do systemd ou tarefa agendada).
pub trait Service: Sync {
    /// Quem para de fato grava antes a marca de intenção com `why`, e a desfaz se a parada falhar.
    fn stop(&self, why: RestartIntent) -> Result<(), String>;
    fn start(&self) -> Result<(), String>;
    /// Liga ou desliga o serviço do front (`vite preview`); sem ele, não faz nada.
    fn front(&self, on: bool) -> Result<(), String>;
}

pub enum Fetched {
    Version { dir: PathBuf, manifest: Manifest, notes: Vec<String> },
    /// O índice não tem pacote para este sistema: a máquina fica no motor `git`.
    NoPlatform(String),
}

/// Baixa e extrai o primeiro pacote do canal; o real é o [`ReleaseFetcher`].
pub trait Fetcher: Sync {
    fn fetch<'a>(&'a self, layout: &'a Layout, channel: &'a str) -> Pin<Box<dyn Future<Output = Result<Fetched, String>> + Send + 'a>>;
}

/// A máquina como a migração a vê; os caminhos vêm de fora para o teste.
pub struct Machine<'a> {
    pub home: PathBuf,
    pub checkout: PathBuf,
    pub windows: bool,
    /// `~/.config/systemd/user`.
    pub systemd_dir: PathBuf,
    /// `%LOCALAPPDATA%\hangar`, onde moram os `.vbs` das tarefas; `None` fora do Windows.
    pub tasks_dir: Option<PathBuf>,
    pub kimi_home: PathBuf,
    pub codex_homes: Vec<PathBuf>,
    /// O binário copiado para `~/.hangar/bin/hangar-launcher`.
    pub launcher_source: PathBuf,
    /// Este processo morre junto com o backend (cgroup da unit; Job da tarefa que mata ao fechar).
    pub in_service_group: bool,
    /// `<config do Claude>/.hangar-update`, onde mora o `aplicados.json` dos passos.
    pub state_dir: PathBuf,
    pub service: &'a dyn Service,
    pub fetcher: &'a dyn Fetcher,
    pub settings: Settings,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome { Migrated(Mode), AlreadyMigrated(Mode), NotMigrated(String), DryRun(Vec<String>) }

/// Um efeito feito, com o que a volta precisa.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Done {
    /// Pasta criada pela migração; a volta a tira só vazia.
    Dir { path: PathBuf },
    /// `backend/<name>` copiado para `~/.hangar/config/<name>` (`copied` = a cópia é nossa) e, no
    /// Linux, trocado por um link (`linked`).
    Data { name: String, copied: bool, linked: bool },
    Launcher { existed: bool },
    Current,
    /// O serviço do front (`hangar-frontend`) desligado, quando existia; a volta o religa.
    Front,
    /// Arquivo gerado reescrito (unit, `.vbs`, `.cmd`, apontadores); `original` em base64, `None` = não existia.
    File { path: PathBuf, original: Option<String> },
    /// Blocos `[[hooks]]` do Kimi tirados, como texto.
    Kimi { path: PathBuf, removed: Vec<String> },
    /// Grupos do `hooks.json` do Codex tirados, por evento.
    Codex { path: PathBuf, removed: Vec<(String, Value)> },
    /// Link que apontava para `target` dentro do checkout.
    Link { path: PathBuf, target: PathBuf },
}

/// O registro da migração; com `date` vazio enquanto ela corre.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Record {
    pub mode: Mode,
    pub date: String,
    pub checkout: PathBuf,
    pub version: Option<String>,
    pub reason: Option<String>,
    pub notes: Vec<String>,
    pub done: Vec<Done>,
}

impl Machine<'_> {
    fn hangar(&self) -> PathBuf { self.home.join(".hangar") }
    fn layout(&self) -> Layout { Layout::new(&self.home) }
    fn config(&self) -> PathBuf { self.hangar().join("config") }
    fn backend(&self) -> PathBuf { self.checkout.join("backend") }
    fn launcher(&self) -> PathBuf { launcher_path(&self.home, self.windows) }
    fn marker(&self) -> PathBuf { self.hangar().join(MARKER) }
    fn partial(&self) -> PathBuf { self.hangar().join(PARTIAL) }
    /// O arquivo que sobe o backend: a unit (Linux) ou o `.vbs` da tarefa (Windows).
    fn service_file(&self) -> Option<PathBuf> {
        let file = if self.windows { self.tasks_dir.as_ref()?.join("hangar-backend.vbs") } else { self.systemd_dir.join("hangar-backend.service") };
        file.is_file().then_some(file)
    }
    /// Uma porta do `.env` em uso: o novo quando existe, senão o do checkout.
    fn env_port(&self, key: &str) -> Result<Option<u16>, String> { crate::user_data::env_port(&self.home, Some(&self.backend()), key) }
    fn sep(&self) -> char { if self.windows { '\\' } else { '/' } }
    /// `<raiz>/backend/hooks/`, como os instaladores gravam no comando do hook.
    fn hooks_needle(&self, root: &Path) -> String { format!("{}{}", root.join("backend").join("hooks").display(), self.sep()) }
}

fn facts(m: &Machine<'_>) -> Result<Facts, String> {
    let checkout = super::dev::read(&m.checkout, false).map_err(|e| format!("não consegui ler o checkout {}: {e}", m.checkout.display()))?;
    Ok(Facts { branch: checkout.branch, dev_requested: m.hangar().join(DEV_REQUESTED).exists() })
}

/// O aviso da migração que a tela ainda tem de mostrar, com a escolha do modo: a máquina que migrou
/// sem ver o aviso (antes da trava do aceite) e a que tem a migração pendente (`migration-offered`).
/// `mode` é o modo de agora; `null` antes de migrar. `root`: onde ler o passo (o `current` ou o checkout).
pub fn pending_warning(home: &Path, root: &Path) -> Option<Value> {
    let mode = pending_mode(home)?;
    let file = root.join("docs").join("atualizacoes").join(format!("{STEP_ID}.md"));
    // Sem o texto o aviso sai assim mesmo: sumir deixaria a migração pendente sem tela que a ofereça.
    let (title, body) = match std::fs::read_to_string(&file).map(|text| super::steps::frontmatter(&text)) {
        Ok((fields, body)) if fields.get("titulo").is_some_and(|t| !t.is_empty()) => (fields["titulo"].clone(), body),
        read => {
            // Uma vez por processo: a tela relê a cada poucos segundos.
            static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                tracing::warn!(file = %file.display(), "aviso da migração sem o texto do passo ({:?}); vai com o título padrão", read.err());
            }
            ("O Hangar passa a se atualizar por pacote".to_owned(), String::new())
        }
    };
    Some(serde_json::json!({"id": STEP_ID, "title": title, "text": body, "choice": "mode", "mode": mode}))
}

/// Se o aviso da migração está pendente, sem ler o texto dele: `Some(modo de agora)`, `Some(None)` antes de migrar.
/// Migrada, vale o aceite. Não migrada com o passo já rodado (`migration-offered`), o aviso volta mesmo aceito:
/// a migração aceita falhou, ou o script não conseguiu ler o aceite, e só a tela a oferece de novo.
pub fn pending_mode(home: &Path) -> Option<Option<Mode>> {
    let layout = Layout::new(home);
    match read_record(&home.join(".hangar").join(MARKER)) {
        // Instalação nova pelo pacote, sem checkout: não houve migração a anunciar.
        Some(record) if record.checkout.as_os_str().is_empty() || record.mode == Mode::NotMigrated => None,
        Some(_) if super::accepted(&layout).contains(STEP_ID) => None,
        Some(record) => Some(Some(record.mode)),
        // Migrando agora (o registro parcial existe): o executor a acompanha.
        None if home.join(".hangar").join(PARTIAL).exists() => None,
        None if super::offered_file(&layout).exists() => Some(None),
        None => None,
    }
}

pub(super) fn read_record(path: &Path) -> Option<Record> { serde_json::from_slice(&std::fs::read(path).ok()?).ok() }

pub(super) fn save(path: &Path, record: &Record) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?;
    crate::runtime::queue::atomic_write(path, &bytes).map_err(|e| format!("não consegui gravar {}: {e}", path.display()))
}

pub(super) fn now() -> String { chrono::Local::now().to_rfc3339() }

fn b64(bytes: &[u8]) -> String { base64::engine::general_purpose::STANDARD.encode(bytes) }

/// Comparação de caminho em texto: o Windows não diferencia caixa.
fn find(hay: &str, needle: &str, windows: bool) -> Option<usize> {
    if windows { hay.to_lowercase().find(&needle.to_lowercase()) } else { hay.find(needle) }
}

/// Troca toda ocorrência de `from` por `to`; `None` quando não há nenhuma.
pub fn retarget(text: &str, from: &str, to: &str, windows: bool) -> Option<String> {
    find(text, from, windows)?;
    let (mut out, mut rest) = (String::new(), text);
    // Minúsculas de ASCII não mudam o tamanho; caminho com outra letra minúscula de tamanho diferente não casa.
    while let Some(at) = find(rest, from, windows).filter(|at| rest.is_char_boundary(at + from.len())) {
        out.push_str(&rest[..at]);
        out.push_str(to);
        rest = &rest[at + from.len()..];
    }
    out.push_str(rest);
    Some(out)
}

/// A unit chamando o lançador estável; o resto dela fica.
pub fn unit_with_launcher(unit: &str, launcher: &Path, workdir: &Path) -> Result<String, String> {
    if !unit.lines().any(|l| l.starts_with("ExecStart=")) { return Err("a unit hangar-backend.service não tem ExecStart=".into()); }
    let lines: Vec<String> = unit.lines().map(|line| {
        if line.starts_with("ExecStart=") { format!("ExecStart=\"{}\" launch backend", launcher.display()) }
        else if line.starts_with("WorkingDirectory=") { format!("WorkingDirectory={}", workdir.display()) }
        else { line.to_owned() }
    }).collect();
    Ok(lines.join("\n") + if unit.ends_with('\n') { "\n" } else { "" })
}

/// O `.vbs` da tarefa chamando o lançador, pelo caminho já resolvido e entre aspas, com o log de antes.
pub fn vbs_with_launcher(old: &str, launcher: &Path, default_log: &Path) -> String {
    let log = old.split("--log \"\"").nth(1).and_then(|rest| rest.split("\"\"").next()).filter(|l| !l.is_empty())
        .map_or_else(|| default_log.display().to_string(), str::to_owned);
    let line = format!("\"{}\" launch backend --log \"{log}\"", launcher.display());
    format!("WScript.Quit CreateObject(\"WScript.Shell\").Run(\"{}\", 0, True)\r\n", line.replace('"', "\"\""))
}

/// UTF-16LE com BOM, o que o `Escrever-Lancador` do instalador grava para o WSH.
pub fn encode_vbs(text: &str) -> Vec<u8> {
    [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect()
}

pub fn decode_vbs(bytes: &[u8]) -> String {
    match bytes.strip_prefix(&[0xFF_u8, 0xFE][..]) {
        Some(rest) => String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        None => bytes.iter().map(|&b| b as char).collect(),
    }
}

/// Tira os blocos `[[hooks]]` cujo comando aponta para `needle`, com o cabeçalho de comentário que o
/// instalador põe antes deles. Devolve o texto novo e os blocos tirados.
pub fn kimi_drop(text: &str, needle: &str, windows: bool) -> (String, Vec<String>) {
    let mut segments: Vec<Vec<&str>> = vec![Vec::new()];
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with('[') { segments.push(Vec::new()); }
        segments.last_mut().expect("um segmento").push(line);
    }
    let ours = |seg: &[&str]| seg.first().is_some_and(|h| h.trim() == "[[hooks]]")
        && seg.iter().any(|l| l.trim_start().starts_with("command") && find(l, needle, windows).is_some());
    let (mut out, mut removed): (Vec<&str>, Vec<String>) = (Vec::new(), Vec::new());
    for seg in &segments {
        if !ours(seg) { out.extend(seg); continue; }
        while out.last().is_some_and(|l| l.trim().is_empty() || l.starts_with("# hangar:") || l.starts_with("# Remova este bloco")) { out.pop(); }
        if !out.is_empty() { out.push("\n"); }
        removed.push(seg.concat());
    }
    (out.concat(), removed)
}

/// Devolve os blocos tirados ao fim do arquivo.
fn kimi_restore(text: &str, removed: &[String]) -> String {
    if removed.is_empty() { return text.to_owned(); }
    let mut out = text.to_owned();
    if !out.is_empty() && !out.ends_with('\n') { out.push('\n'); }
    for block in removed {
        out.push('\n');
        out.push_str(block);
        if !block.ends_with('\n') { out.push('\n'); }
    }
    out
}

/// Tira do `hooks.json` do Codex os hooks cujo comando aponta para `needle`; grupo que fica vazio sai.
pub fn codex_drop(doc: &mut Value, needle: &str, windows: bool) -> Vec<(String, Value)> {
    let mut removed = Vec::new();
    let Some(events) = doc.get_mut("hooks").and_then(Value::as_object_mut) else { return removed };
    for (event, groups) in events.iter_mut() {
        let Some(groups) = groups.as_array_mut() else { continue };
        groups.retain_mut(|group| {
            let Some(hooks) = group.get_mut("hooks").and_then(Value::as_array_mut) else { return true };
            let (ours, theirs): (Vec<Value>, Vec<Value>) = hooks.drain(..)
                .partition(|h| h.get("command").and_then(Value::as_str).is_some_and(|c| find(c, needle, windows).is_some()));
            *hooks = theirs;
            if !ours.is_empty() {
                let mut taken = group.clone();
                taken["hooks"] = Value::Array(ours);
                removed.push((event.clone(), taken));
            }
            !group["hooks"].as_array().is_some_and(Vec::is_empty)
        });
    }
    removed
}

fn codex_restore(doc: &mut Value, removed: &[(String, Value)]) {
    if !doc.is_object() { *doc = Value::Object(Default::default()); }
    if !doc.get("hooks").is_some_and(Value::is_object) { doc["hooks"] = Value::Object(Default::default()); }
    for (event, group) in removed {
        let list = &mut doc["hooks"][event.as_str()];
        if !list.is_array() { *list = Value::Array(Vec::new()); }
        if let Some(list) = list.as_array_mut() { list.push(group.clone()); }
    }
}

fn write_json(path: &Path, doc: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(doc).map_err(|e| e.to_string())? + "\n";
    crate::runtime::queue::atomic_write(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

fn remove_tree(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(unix)]
fn symlink(target: &Path, link: &Path) -> std::io::Result<()> { std::os::unix::fs::symlink(target, link) }

#[cfg(windows)]
fn symlink(_target: &Path, _link: &Path) -> std::io::Result<()> { Err(std::io::Error::other("sem link de arquivo no Windows")) }

/// Troca `path` por um link para `target` sem instante sem nome: link novo ao lado e `rename`.
fn relink(path: &Path, target: &Path) -> std::io::Result<()> {
    let fresh = path.with_file_name(format!(".{}.pacote-link", path.file_name().and_then(|n| n.to_str()).unwrap_or("x")));
    let _ = std::fs::remove_file(&fresh);
    symlink(target, &fresh)?;
    std::fs::rename(&fresh, path).inspect_err(|_| { let _ = std::fs::remove_file(&fresh); })
}

/// O que impede a migração, conferido antes de parar qualquer coisa.
fn preflight(m: &Machine<'_>, service: &Path) -> Result<(), String> {
    for name in DATA {
        let (old, new) = (m.backend().join(name), m.config().join(name));
        let Ok(meta) = std::fs::symlink_metadata(&old) else { continue };
        if meta.is_symlink() { return Err(format!("{} já é um link; confira à mão antes de migrar", old.display())); }
        if std::fs::symlink_metadata(&new).is_ok() && (meta.is_dir() || std::fs::read(&old).ok() != std::fs::read(&new).ok()) {
            return Err(format!("{} já existe e é diferente de {}; confira à mão antes de migrar", new.display(), old.display()));
        }
    }
    if !m.windows {
        let unit = std::fs::read_to_string(service).map_err(|e| format!("{}: {e}", service.display()))?;
        unit_with_launcher(&unit, &m.launcher(), &m.hangar())?;
    }
    Ok(())
}

/// As frases do plano, para o `--dry-run` e o registro.
fn plan(m: &Machine<'_>, mode: Mode, why: Option<&str>, channel: &str, service: &Path) -> Vec<String> {
    let target = if mode == Mode::Package { "a versão baixada".to_owned() } else { m.checkout.display().to_string() };
    let mut lines = vec![match mode {
        Mode::Package => format!("modo: pacote; baixar o pacote mais novo do canal {channel}"),
        _ => format!("modo: desenvolvedor ({}); nada é baixado", why.unwrap_or("")),
    }];
    lines.push(format!("parar o backend ({})", service.display()));
    for name in DATA.iter().filter(|n| m.backend().join(n).exists()) {
        lines.push(format!("copiar {} para {}{}", m.backend().join(name).display(), m.config().join(name).display(),
            if m.windows { " (o antigo fica como cópia)" } else { " e deixar um link no lugar antigo" }));
    }
    lines.push(format!("copiar o lançador para {}", m.launcher().display()));
    lines.push(format!("criar {} -> {target}", m.layout().current().display()));
    lines.push(format!("regravar {} para chamar \"{}\" launch backend", service.display(), m.launcher().display()));
    lines.push(format!("tirar do Kimi e do Codex os hooks de {}", m.hooks_needle(&m.checkout)));
    lines.push(if m.windows { "apontar os atalhos .cmd para %USERPROFILE%\\.hangar\\current".to_owned() }
        else { format!("apontar para {} os links de {} que vão ao checkout", m.layout().current().display(), LINK_DIRS.join(", ")) });
    lines.push("regravar ~/.hangar/backend-dir, ~/.hangar/install-root-dir e ~/.hangar/plugin-dir".to_owned());
    lines.push("tirar o serviço do front (vite), se houver, guardado em ~/.hangar: a porta dele passa a ser do servidor".to_owned());
    lines.push("subir o backend e provar o servidor em modo rust".to_owned());
    lines.push(format!("gravar {}", m.marker().display()));
    lines
}

/// Grava um passo feito no registro parcial.
fn push(m: &Machine<'_>, record: &mut Record, done: Done) -> Result<(), String> {
    record.done.push(done);
    save(&m.partial(), record)
}

fn create_dir(m: &Machine<'_>, record: &mut Record, dir: &Path) -> Result<(), String> {
    if dir.exists() { return Ok(()); }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    #[cfg(unix)]
    if dir == m.config() {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    push(m, record, Done::Dir { path: dir.to_path_buf() })
}

/// Reescreve um arquivo gerado guardando o original.
fn rewrite(m: &Machine<'_>, record: &mut Record, path: &Path, new: &[u8]) -> Result<(), String> {
    let original = std::fs::read(path).ok();
    if original.as_deref() == Some(new) { return Ok(()); }
    // Registrado antes: se a escrita cair no meio, a volta repõe o original.
    push(m, record, Done::File { path: path.to_path_buf(), original: original.as_deref().map(b64) })?;
    crate::runtime::queue::atomic_write(path, new).map_err(|e| format!("{}: {e}", path.display()))
}

/// `~/.hangar/bin/hangar-launcher`: o lançador estável que a unit e as tarefas chamam.
pub(crate) fn launcher_path(home: &Path, windows: bool) -> PathBuf {
    home.join(".hangar").join("bin").join(if windows { "hangar-launcher.exe" } else { "hangar-launcher" })
}

/// Nome temporário próprio de cada escrita, ao lado do alvo: duas escritas ao mesmo tempo (a subida e
/// o instalador) não gravam no mesmo arquivo nem renomeiam o pela metade da outra.
pub(crate) fn temp_path(target: &Path) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    target.with_file_name(format!(".{name}.{}-{nanos}-{seq}.new", std::process::id()))
}

/// Copia o lançador com nome temporário e `rename`: um lançador pela metade nunca tem o nome final.
pub(crate) fn write_launcher(source: &Path, launcher: &Path) -> Result<(), String> {
    let bytes = std::fs::read(source).map_err(|e| format!("não consegui ler o lançador {}: {e}", source.display()))?;
    let tmp = temp_path(launcher);
    std::fs::write(&tmp, &bytes).and_then(|()| {
        #[cfg(unix)]
        { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?; }
        std::fs::rename(&tmp, launcher).or_else(|error| {
            if !cfg!(windows) || !launcher.exists() { return Err(error); }
            replace_aside(&tmp, launcher, &mut |from, to| std::fs::rename(from, to))
        })
    }).map_err(|e| { let _ = std::fs::remove_file(&tmp); format!("não consegui gravar o lançador {}: {e}", launcher.display()) })
}

/// No Windows o lançador em execução não pode ser substituído, mas pode mudar de nome: ele vai para
/// `.old` e o novo entra. Se o novo não entra, o de antes volta ao nome: a tarefa nunca fica sem lançador.
pub(super) fn replace_aside(tmp: &Path, target: &Path, rename: &mut dyn FnMut(&Path, &Path) -> std::io::Result<()>) -> std::io::Result<()> {
    let aside = target.with_extension("old");
    let _ = std::fs::remove_file(&aside);
    rename(target, &aside)?;
    rename(tmp, target).map_err(|error| match rename(&aside, target) {
        Ok(()) => error,
        Err(back) => std::io::Error::other(format!("{error}; e o lançador anterior não voltou de {}: {back}", aside.display())),
    })
}

/// Renova o lançador estável com o `hangar-server` da versão `version`. Máquina sem o lançador
/// (checkout, Windows sem pacote) ou versão sem `bin/` (modo desenvolvedor) fica como está.
/// Devolve se trocou. Versão que sobe direto (`boot: direct`) sem o binário é erro: o lançador
/// antigo ficaria sem saber subi-la.
pub fn refresh_launcher(home: &Path, version: &Path, windows: bool) -> Result<bool, String> {
    let launcher = launcher_path(home, windows);
    let source = version.join("bin").join(if windows { "hangar-server.exe" } else { "hangar-server" });
    if !launcher.exists() { return Ok(false); }
    if !source.is_file() {
        let manifest = std::fs::read(version.join("manifest.json")).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        if manifest.as_ref().and_then(|manifest| manifest.get("boot")).and_then(Value::as_str) == Some("direct") {
            tracing::warn!(code = "launcher_source_missing", version = %version.display(), "versão que sobe direto sem bin/hangar-server: lançador não renovado");
            return Err(format!("launcher_source_missing: a versão sobe direto (boot: direct) e não tem {}", source.display()));
        }
        return Ok(false);
    }
    let len = |p: &Path| std::fs::metadata(p).map(|m| m.len()).ok();
    let same = len(&launcher) == len(&source)
        && std::fs::read(&launcher).ok().zip(std::fs::read(&source).ok()).is_some_and(|(a, b)| a == b);
    if same { return Ok(false); }
    write_launcher(&source, &launcher).map(|()| true)
}

/// Os efeitos, na ordem; cada um entra no registro assim que feito.
fn apply(m: &Machine<'_>, record: &mut Record, target: &Path, service: &Path) -> Result<(), String> {
    let current = m.layout().current();
    // Dados do usuário.
    create_dir(m, record, &m.config())?;
    for name in DATA {
        let (old, new) = (m.backend().join(name), m.config().join(name));
        if std::fs::symlink_metadata(&old).is_err() { continue; }
        let copied = std::fs::symlink_metadata(&new).is_err();
        if copied {
            // Cópia com nome temporário e `rename`: uma cópia pela metade nunca tem o nome final.
            let tmp = m.config().join(format!(".{name}.copiando"));
            let copy = remove_tree(&tmp).and_then(|()| copy_tree(&old, &tmp)).and_then(|()| std::fs::rename(&tmp, &new));
            if let Err(e) = copy {
                let _ = remove_tree(&tmp);
                return Err(format!("não consegui copiar {} para {}: {e}", old.display(), new.display()));
            }
        }
        push(m, record, Done::Data { name: name.to_owned(), copied, linked: false })?;
        if !m.windows {
            // Pasta não se troca por `rename` por cima: a original sai do lugar antes.
            let aside = old.with_file_name(format!(".{name}.pre-pacote"));
            if old.is_dir() { std::fs::rename(&old, &aside).map_err(|e| format!("{}: {e}", old.display()))?; }
            if let Err(e) = relink(&old, &new) {
                if aside.exists() { let _ = std::fs::rename(&aside, &old); }
                return Err(format!("não consegui deixar o link em {}: {e}", old.display()));
            }
            if let Some(Done::Data { linked, .. }) = record.done.last_mut() { *linked = true; }
            save(&m.partial(), record)?;
            let _ = remove_tree(&aside);
        }
    }
    // Lançador estável, fora das versões: a unit e as tarefas o chamam.
    let launcher = m.launcher();
    create_dir(m, record, launcher.parent().expect("bin"))?;
    push(m, record, Done::Launcher { existed: launcher.exists() })?;
    write_launcher(&m.launcher_source, &launcher)?;
    // O apontador.
    push(m, record, Done::Current)?;
    super::swap(&m.layout(), target).map_err(|e| e.to_string())?;
    // O serviço chama o lançador.
    let old = std::fs::read(service).map_err(|e| format!("{}: {e}", service.display()))?;
    let new = if m.windows {
        let log = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default().join(r"hangar\logs\privado\hangar-backend.log");
        encode_vbs(&vbs_with_launcher(&decode_vbs(&old), &launcher, &log))
    } else {
        unit_with_launcher(&String::from_utf8_lossy(&old), &launcher, &m.hangar())?.into_bytes()
    };
    rewrite(m, record, service, &new)?;
    // A tela pelo `vite preview` na porta do front: na máquina migrada quem atende essa porta é o
    // próprio servidor (`routes::front_address`), com a tela da versão (ou do `frontend/dist` do
    // checkout, no modo desenvolvedor). Sem o serviço, nada a fazer.
    push(m, record, Done::Front)?;
    m.service.front(false)?;
    // Hooks que apontam para o checkout: o Kimi só acrescenta e o Codex não troca hook de outro checkout.
    let needle = m.hooks_needle(&m.checkout);
    // Arquivo que não se lê fica como está, com nota: o hook velho dele segue apontando para o checkout.
    let unread = |record: &mut Record, path: &Path, e: &dyn std::fmt::Display| {
        record.notes.push(format!("não li {} ({e}); os hooks de lá que apontam para o checkout ficaram", path.display()));
        save(&m.partial(), record)
    };
    let kimi = m.kimi_home.join("config.toml");
    match std::fs::read_to_string(&kimi) {
        Ok(text) => {
            let (new, removed) = kimi_drop(&text, &needle, m.windows);
            if !removed.is_empty() {
                push(m, record, Done::Kimi { path: kimi.clone(), removed })?;
                crate::runtime::queue::atomic_write(&kimi, new.as_bytes()).map_err(|e| format!("{}: {e}", kimi.display()))?;
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => unread(record, &kimi, &e)?,
    }
    for home in &m.codex_homes {
        let path = home.join("hooks.json");
        let read = match std::fs::read(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => Err(e.to_string()),
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes).map_err(|e| e.to_string()),
        };
        let mut doc = match read {
            Ok(doc) => doc,
            Err(e) => { unread(record, &path, &e)?; continue; }
        };
        let removed = codex_drop(&mut doc, &needle, m.windows);
        if !removed.is_empty() {
            push(m, record, Done::Codex { path: path.clone(), removed })?;
            write_json(&path, &doc)?;
        }
    }
    // Atalhos e links pelo `current`.
    if m.windows {
        let from = format!("{}\\", m.checkout.join("scripts").display());
        let bin = m.home.join(".local").join("bin");
        for entry in std::fs::read_dir(&bin).into_iter().flatten().flatten() {
            let path = entry.path();
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd")) { continue; }
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(e) => {
                    record.notes.push(format!("não li o atalho {} ({e}); ele segue apontando para o checkout", path.display()));
                    save(&m.partial(), record)?;
                    continue;
                }
            };
            if let Some(new) = retarget(&text, &from, r"%USERPROFILE%\.hangar\current\scripts\", true) {
                rewrite(m, record, &path, new.as_bytes())?;
            }
        }
    } else {
        for dir in LINK_DIRS.map(|d| m.home.join(d)) {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                let Ok(raw) = std::fs::read_link(&path) else { continue };
                let Ok(rest) = dir.join(&raw).strip_prefix(&m.checkout).map(Path::to_path_buf) else { continue };
                push(m, record, Done::Link { path: path.clone(), target: raw })?;
                relink(&path, &current.join(rest)).map_err(|e| format!("{}: {e}", path.display()))?;
            }
        }
    }
    // Apontadores que os scripts e o wrapper leem.
    let (from, to) = (format!("{}{}", m.checkout.display(), m.sep()), format!("{}{}", current.display(), m.sep()));
    for name in ["backend-dir", "plugin-dir"] {
        let path = m.hangar().join(name);
        match std::fs::read_to_string(&path) {
            Ok(text) => if let Some(new) = retarget(&text, &from, &to, m.windows) { rewrite(m, record, &path, new.as_bytes())?; },
            Err(_) if name == "backend-dir" => rewrite(m, record, &path, format!("{}\n", current.join("backend").display()).as_bytes())?,
            Err(_) => {}
        }
    }
    // O ponteiro novo leva a raiz; o servidor o regrava ao subir.
    rewrite(m, record, &m.hangar().join("install-root-dir"), format!("{}\n", current.display()).as_bytes())?;
    Ok(())
}

/// Tira do Kimi e de cada Codex os hooks que chamam o lançador estável. O caminho vai cru e com a
/// barra invertida dobrada (o TOML do Kimi o grava como texto JSON). Devolve o que não deu.
fn drop_launcher_hooks(m: &Machine<'_>) -> Vec<String> {
    let copy = crate::codex_setup::hook_command::hooks_path(&m.home, m.windows);
    [m.launcher(), copy].iter().flat_map(|program| drop_program_hooks(m, program)).collect()
}

fn drop_program_hooks(m: &Machine<'_>, program: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    let raw = program.display().to_string();
    let needles = [raw.clone(), raw.replace('\\', "\\\\")];
    let kimi = m.kimi_home.join("config.toml");
    match std::fs::read_to_string(&kimi) {
        Ok(text) => {
            let mut new = text.clone();
            for needle in &needles { new = kimi_drop(&new, needle, m.windows).0; }
            if new != text && let Err(e) = crate::runtime::queue::atomic_write(&kimi, new.as_bytes()) {
                problems.push(format!("{}: os hooks do lançador não saíram: {e}", kimi.display()));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => problems.push(format!("{}: ilegível ({e}); os hooks do lançador ficaram", kimi.display())),
    }
    for home in &m.codex_homes {
        let path = home.join("hooks.json");
        let mut doc = match std::fs::read(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => { problems.push(format!("{}: ilegível ({e}); os hooks do lançador ficaram", path.display())); continue; }
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(doc) => doc,
                Err(e) => { problems.push(format!("{}: ilegível ({e}); os hooks do lançador ficaram", path.display())); continue; }
            },
        };
        if !codex_drop(&mut doc, &raw, m.windows).is_empty() && let Err(e) = write_json(&path, &doc) {
            problems.push(format!("{}: os hooks do lançador não saíram: {e}", path.display()));
        }
    }
    problems
}

/// Arquivo apagado depois da migração volta só com o que ela tirou.
fn absent_is_empty(read: std::io::Result<String>) -> std::io::Result<String> {
    match read {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        other => other,
    }
}

/// Desfaz os efeitos do fim para o começo; devolve o que não voltou.
fn revert(m: &Machine<'_>, done: &[Done]) -> Vec<String> {
    let mut failures = Vec::new();
    let mut fail = |what: String| { tracing::warn!("migrate: {what}"); failures.push(what) };
    let current = m.layout().current();
    for item in done.iter().rev() {
        match item {
            Done::Dir { path } => match std::fs::remove_dir(path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => fail(format!("{} não saiu ({e}); o que sobrou dentro dela não é da migração", path.display())),
                Ok(()) => {}
            },
            Done::Data { name, copied, linked } => {
                let (old, new) = (m.backend().join(name), m.config().join(name));
                if *linked && std::fs::symlink_metadata(&old).is_ok_and(|meta| meta.is_symlink()) { let _ = std::fs::remove_file(&old); }
                // O dado mais novo é o do lugar novo: ele volta inteiro.
                if std::fs::symlink_metadata(&new).is_ok() {
                    let restored = remove_tree(&old).and_then(|()| copy_tree(&new, &old));
                    if let Err(e) = restored { fail(format!("{} não voltou de {}: {e}", old.display(), new.display())); continue; }
                    if *copied && let Err(e) = remove_tree(&new) { fail(format!("{} não saiu: {e}", new.display())); }
                }
            }
            Done::Launcher { existed } => if !existed {
                // Os hooks gravados depois da migração chamam o lançador; sem ele, falhariam a cada
                // evento. O servidor do checkout grava os dele na subida.
                for problem in drop_launcher_hooks(m) { fail(problem); }
                if let Err(e) = remove_tree(&m.launcher()) {
                    fail(format!("{} não saiu: {e}", m.launcher().display()));
                }
                let copy = crate::codex_setup::hook_command::hooks_path(&m.home, m.windows);
                for path in [copy.with_extension("version"), copy] {
                    if let Err(e) = remove_tree(&path) { fail(format!("{} não saiu: {e}", path.display())); }
                }
            },
            Done::Current => if let Err(e) = super::remove_link(&current) { fail(format!("{} não saiu: {e}", current.display())); },
            Done::Front => if let Err(e) = m.service.front(true) { fail(format!("o serviço do front não voltou: {e}")); },
            Done::File { path, original } => {
                let result = match original.as_deref().map(|o| base64::engine::general_purpose::STANDARD.decode(o)) {
                    Some(Ok(bytes)) => crate::runtime::queue::atomic_write(path, &bytes).map_err(|e| e.to_string()),
                    Some(Err(e)) => Err(e.to_string()),
                    None => remove_tree(path).map_err(|e| e.to_string()),
                };
                if let Err(e) = result { fail(format!("{} não voltou: {e}", path.display())); }
            }
            // Ilegível fica como está: regravar só com os blocos devolvidos apagaria o resto do arquivo.
            Done::Kimi { path, removed } => {
                let text = match absent_is_empty(std::fs::read_to_string(path)) {
                    Ok(text) => text,
                    Err(e) => { fail(format!("{} não voltou: ilegível ({e}), ficou como estava", path.display())); continue; }
                };
                let (text, _) = kimi_drop(&text, &m.hooks_needle(&current), m.windows);
                let native = current.join("bin").join(if m.windows {"hangar-server.exe"} else {"hangar-server"});
                let (text, _) = kimi_drop(&text, &native.to_string_lossy(), m.windows);
                if let Err(e) = crate::runtime::queue::atomic_write(path, kimi_restore(&text, removed).as_bytes()) {
                    fail(format!("{} não voltou: {e}", path.display()));
                }
            }
            Done::Codex { path, removed } => {
                let read = match std::fs::read(path) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
                    Err(e) => Err(e.to_string()),
                    Ok(bytes) => serde_json::from_slice::<Value>(&bytes).map_err(|e| e.to_string()),
                };
                let mut doc = match read {
                    Ok(doc) => doc,
                    Err(e) => { fail(format!("{} não voltou: ilegível ({e}), ficou como estava", path.display())); continue; }
                };
                codex_drop(&mut doc, &m.hooks_needle(&current), m.windows);
                codex_restore(&mut doc, removed);
                if let Err(e) = write_json(path, &doc) { fail(format!("{} não voltou: {e}", path.display())); }
            }
            Done::Link { path, target } => if let Err(e) = relink(path, target) { fail(format!("{} não voltou para {}: {e}", path.display(), target.display())); },
        }
    }
    failures
}

/// A parada da migração: a subida seguinte diz que a saída foi ela (`migrate`) ou a volta dela (`rollback`).
fn intent(cause: &'static str) -> RestartIntent { RestartIntent::new(hangar_api::status::ExitKind::Update, cause) }

/// Volta a máquina como estava e sobe o backend de antes. `running`: o backend novo está de pé.
fn roll_back(m: &Machine<'_>, record: &Record, running: bool, why: String) -> String {
    // Desfazer com o backend novo de pé trocaria os dados e o `current` debaixo dele.
    if running && let Err(e) = m.service.stop(intent("rollback")) {
        return format!("{why}; e o backend novo não parou ({e}), então a volta não mexeu em nada: a máquina segue migrada \
            pela metade, com o registro em {}; pare o backend e rode `hangar-server migrate-package --undo`", m.partial().display());
    }
    let failures = revert(m, &record.done);
    let started = m.service.start();
    if failures.is_empty() { let _ = std::fs::remove_file(m.partial()); }
    let mut message = format!("{why}; a migração foi desfeita");
    if !failures.is_empty() {
        message += &format!(", menos: {} (o registro ficou em {})", failures.join("; "), m.partial().display());
    }
    if let Err(e) = started { message += &format!("; e o backend de antes não subiu: {e}"); }
    message
}

/// Parar o backend mataria quem morre junto com ele: recusa antes de qualquer efeito.
fn refuse_inside_service(m: &Machine<'_>) -> Result<(), String> {
    if !m.in_service_group { return Ok(()); }
    Err("a migração está rodando dentro do serviço do backend, e parar o backend a mataria no meio; \
         rode-a fora dele (o Atualizar do motor git já roda num escopo próprio)".into())
}

fn lock(m: &Machine<'_>) -> Result<UpdateLock, String> {
    UpdateLock::try_acquire(&m.layout()).map_err(|e| match e {
        UpdateError::Locked => "uma atualização está rodando nesta máquina; tente de novo depois".to_owned(),
        e => e.to_string(),
    })
}

/// Desfaz a tentativa registrada em `migration.partial.json` e sobe o backend de antes (o do
/// checkout, que nunca saiu do lugar). `Ok(false)`: não havia tentativa.
fn undo_interrupted(m: &Machine<'_>) -> Result<bool, String> {
    if !m.partial().exists() { return Ok(false); }
    let record = read_record(&m.partial()).ok_or_else(|| format!("o registro {} está ilegível; confira à mão", m.partial().display()))?;
    m.service.stop(intent("migrate")).map_err(|e| format!("o backend não parou para desfazer a migração interrompida: {e}"))?;
    let failures = revert(m, &record.done);
    let started = m.service.start();
    if !failures.is_empty() {
        return Err(format!("a migração interrompida não voltou inteira: {} (o registro ficou em {})", failures.join("; "), m.partial().display()));
    }
    let _ = std::fs::remove_file(m.partial());
    started.map_err(|e| format!("a migração interrompida foi desfeita, mas o backend não subiu: {e}"))?;
    Ok(true)
}

/// Migra até o fim ou até `interrupt` (SIGTERM, SIGINT, Ctrl-Break): interrompida, desfaz o que
/// estiver registrado antes de devolver, inclusive durante a espera da prova.
pub async fn migrate_until<H: HealthProbe>(m: &Machine<'_>, health: &H, dry_run: bool, interrupt: impl Future<Output = ()>) -> Result<Outcome, String> {
    tokio::select! {
        biased;
        result = migrate(m, health, dry_run) => result,
        () = interrupt => Err(match undo_interrupted(m) {
            Ok(true) => "a migração foi interrompida e desfeita; o backend voltou ao checkout".to_owned(),
            Ok(false) => "a migração foi interrompida antes de mudar a máquina".to_owned(),
            Err(e) => format!("a migração foi interrompida e a volta falhou: {e}"),
        }),
    }
}

/// Migra. `dry_run` só devolve o plano, sem mudar nada.
pub async fn migrate<H: HealthProbe>(m: &Machine<'_>, health: &H, dry_run: bool) -> Result<Outcome, String> {
    if let Some(record) = read_record(&m.marker()) {
        // O registro do passo pode ter falhado na rodada que migrou: refaz, e a falha agora para aqui.
        if record.mode != Mode::NotMigrated && !dry_run
            && !super::steps::applied(&m.state_dir).map_err(|e| format!("já migrada, mas {e}"))?.contains(STEP_ID) {
            super::steps::mark(&m.state_dir, STEP_ID).map_err(|e| format!("já migrada, mas {e}"))?;
        }
        return Ok(Outcome::AlreadyMigrated(record.mode));
    }
    // Uma tentativa morta no meio (SIGKILL, queda de energia) é desfeita antes de começar de novo.
    if m.partial().exists() {
        if dry_run {
            return Ok(Outcome::DryRun(vec![format!("desfazer a migração interrompida registrada em {}", m.partial().display()),
                "depois, migrar do começo (o plano dela sai num --dry-run seguinte)".to_owned()]));
        }
        refuse_inside_service(m)?;
        let _lock = lock(m)?;
        undo_interrupted(m)?;
    }
    if std::fs::symlink_metadata(m.layout().current()).is_ok() {
        return Err(format!("{} já existe sem a marca da migração; confira à mão", m.layout().current().display()));
    }
    let not_migrated = |reason: String| -> Result<Outcome, String> {
        if !dry_run {
            save(&m.marker(), &Record { mode: Mode::NotMigrated, date: now(), checkout: m.checkout.clone(), version: None,
                reason: Some(reason.clone()), notes: Vec::new(), done: Vec::new() })?;
        }
        Ok(Outcome::NotMigrated(reason))
    };
    let Some(service) = m.service_file() else {
        return not_migrated("sem a unit nem a tarefa do backend, não há como parar e subir o servidor; a máquina segue no motor git".into());
    };
    let facts = facts(m)?;
    let (mode, why) = decide(&facts);
    let channel = channel(&facts);
    preflight(m, &service)?;
    if dry_run { return Ok(Outcome::DryRun(plan(m, mode, why.as_deref(), channel, &service))); }
    refuse_inside_service(m)?;
    let _lock = lock(m)?;
    let (target, manifest, notes) = match mode {
        Mode::Package => match m.fetcher.fetch(&m.layout(), channel).await? {
            Fetched::Version { dir, manifest, notes } => (dir, Some(manifest), notes),
            Fetched::NoPlatform(reason) => return not_migrated(reason),
        },
        _ => (m.checkout.clone(), None, Vec::new()),
    };
    let before = match health.read().await { Reading::Rust { pid, .. } => pid, _ => None };
    let mut record = Record { mode, date: String::new(), checkout: m.checkout.clone(), version: manifest.as_ref().map(|x| x.version.clone()),
        reason: why, notes, done: Vec::new() };
    // O registro nasce antes de parar: morte daqui em diante sempre deixa o que desfazer.
    save(&m.partial(), &record)?;
    if let Err(e) = m.service.stop(intent("migrate")) {
        let _ = m.service.start();
        let _ = std::fs::remove_file(m.partial());
        return Err(format!("o backend não parou: {e}; nada foi mudado"));
    }
    if let Err(why) = apply(m, &mut record, &target, &service) {
        return Err(roll_back(m, &record, false, why));
    }
    if let Err(e) = m.service.start() {
        return Err(roll_back(m, &record, true, format!("o backend não subiu: {e}")));
    }
    let proved = match &manifest {
        Some(manifest) => super::wait_rust(health, manifest, before, &m.settings).await,
        None => super::wait_new(health, before, &m.settings).await,
    };
    if let Err(why) = proved { return Err(roll_back(m, &record, true, why)); }
    // A migração já valeu: registro que falha vira aviso, e a tela anuncia o passo de novo.
    if let Err(e) = super::steps::mark(&m.state_dir, STEP_ID) { record.notes.push(e.to_string()); }
    record.date = now();
    save(&m.marker(), &record)?;
    let _ = std::fs::remove_file(m.partial());
    // Já decidiu o modo; ficando, ela voltaria a valer numa migração depois de um `--undo`.
    let _ = std::fs::remove_file(m.hangar().join(DEV_REQUESTED));
    Ok(Outcome::Migrated(mode))
}

/// Reaponta tudo para o checkout e devolve os dados ao lugar antigo; o checkout nunca saiu dali.
pub async fn undo<H: HealthProbe>(m: &Machine<'_>, health: &H) -> Result<(), String> {
    let (path, record) = [m.marker(), m.partial()].into_iter().find_map(|p| Some((p.clone(), read_record(&p)?)))
        .ok_or("esta máquina não tem migração para desfazer")?;
    if record.mode == Mode::NotMigrated {
        return std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()));
    }
    refuse_inside_service(m)?;
    let _lock = lock(m)?;
    let before = match health.read().await { Reading::Rust { pid, .. } => pid, _ => None };
    m.service.stop(intent("migrate")).map_err(|e| format!("o backend não parou: {e}; nada foi desfeito"))?;
    let failures = revert(m, &record.done);
    if failures.is_empty() {
        let _ = std::fs::remove_file(&path);
    }
    m.service.start().map_err(|e| format!("a migração foi desfeita, mas o backend não subiu: {e}"))?;
    if !failures.is_empty() { return Err(format!("não voltaram: {}", failures.join("; "))); }
    super::wait_new(health, before, &m.settings).await
}

/// A unit do systemd ou as tarefas agendadas, pelo shell do sistema.
pub struct SystemService {
    pub runner: std::sync::Arc<dyn StepRunner + Send + Sync>,
    pub windows: bool,
    pub checkout: PathBuf,
    pub port: u16,
    /// A pasta da marca de intenção é o `~/.hangar` daqui.
    pub home: PathBuf,
}

impl SystemService {
    fn run(&self, command: &str) -> Result<(), String> {
        let run = self.runner.run(command, &self.checkout);
        match run.code {
            Some(0) => Ok(()),
            code => Err(format!("{command} saiu com {code:?}: {}", run.output.trim())),
        }
    }
}

/// Aspa simples do PowerShell, inclusive as tipográficas que ele também aceita.
fn ps_quote(path: &Path) -> String {
    path.display().to_string().chars().flat_map(|c| if matches!(c, '\'' | '‘' | '’' | '‚' | '‛') { vec![c, c] } else { vec![c] }).collect()
}

impl SystemService {
    fn stop_unit(&self) -> Result<(), String> {
        if !self.windows { return self.run("systemctl --user stop hangar-backend.service"); }
        let helper = self.checkout.join("scripts").join("windows-tasks.ps1");
        self.run(&format!("powershell -NoProfile -ExecutionPolicy Bypass -Command \"{}\"", super::restart::guarded_ps(&format!(
            ". '{}'; Restart-HangarTask 'hangar-backend' {} '{}' -NoStart", ps_quote(&helper), self.port, ps_quote(&self.checkout.join("backend"))))))
    }
}

impl Service for SystemService {
    fn stop(&self, why: RestartIntent) -> Result<(), String> {
        let marked = super::stop_intent::mark(&why, &Layout::new(&self.home).hangar);
        let stopped = self.stop_unit();
        marked.settle(&stopped);
        stopped
    }

    fn start(&self) -> Result<(), String> {
        if self.windows { return self.run("powershell -NoProfile -Command \"Start-ScheduledTask -TaskName hangar-backend\""); }
        self.run("systemctl --user daemon-reload && systemctl --user start hangar-backend.service")
    }

    fn front(&self, on: bool) -> Result<(), String> { self.run(&front_command(self.windows, on, &self.checkout)) }
}

/// Tira ou devolve o serviço do front (`vite preview`), quando existe. Na máquina migrada a porta
/// dele é do servidor (`routes::front_address`). Tirar, e não só desligar: o reinício do Atualizar
/// sobe a unit que existe (`restart.rs`) e recusa a tarefa desabilitada (`windows-tasks.ps1`). O
/// original fica em `~/.hangar`, e é de lá que o `--undo` o devolve. `checkout`: de onde o vite roda.
pub fn front_command(windows: bool, on: bool, checkout: &Path) -> String {
    if windows {
        let bak = "(Join-Path $env:USERPROFILE '.hangar\\hangar-frontend.task.xml')";
        let helper = ps_quote(&checkout.join("scripts").join("windows-tasks.ps1"));
        let action = if on {
            format!("if (Test-Path -LiteralPath {bak}) {{ Register-ScheduledTask -TaskName hangar-frontend -Xml (Get-Content -Raw -LiteralPath {bak}) -Force | Out-Null; \
                Remove-Item -LiteralPath {bak}; Start-ScheduledTask -TaskName hangar-frontend }}")
        } else {
            format!("if (Get-ScheduledTask -TaskName hangar-frontend -ErrorAction SilentlyContinue) {{ \
                Export-ScheduledTask -TaskName hangar-frontend | Set-Content -Encoding Unicode -LiteralPath {bak}; \
                Stop-ScheduledTask -TaskName hangar-frontend; . '{helper}'; Stop-HangarFrontend '{}'; \
                Unregister-ScheduledTask -TaskName hangar-frontend -Confirm:$false }}", ps_quote(checkout))
        };
        // `Stop`: falha em qualquer comando sai com erro, não só no último.
        return format!("powershell -NoProfile -ExecutionPolicy Bypass -Command \"{}\"",
            super::restart::guarded_ps(&format!("$ErrorActionPreference = 'Stop'; {action}")));
    }
    let unit = "\"${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/hangar-frontend.service\"";
    let bak = "\"$HOME/.hangar/hangar-frontend.service.pre-pacote\"";
    if on {
        format!("if [ -f {bak} ]; then mv {bak} {unit} && systemctl --user daemon-reload && systemctl --user enable --now hangar-frontend.service; fi")
    } else {
        format!("if [ -f {unit} ]; then systemctl --user disable --now hangar-frontend.service && mkdir -p \"$HOME/.hangar\" \
            && mv {unit} {bak} && systemctl --user daemon-reload; fi")
    }
}

/// O primeiro pacote, da release, e a tela web da chave dele quando ela está ligada.
pub struct ReleaseFetcher {
    pub client: reqwest::Client,
    pub platform: String,
    pub home: PathBuf,
    pub deadline: Duration,
    /// Onde moram as releases ([`super::RELEASE_BASE`]; o teste troca).
    pub base_url: String,
}

impl Fetcher for ReleaseFetcher {
    fn fetch<'a>(&'a self, layout: &'a Layout, channel: &'a str) -> Pin<Box<dyn Future<Output = Result<Fetched, String>> + Send + 'a>> {
        Box::pin(async move {
            let release = Release { base_url: self.base_url.clone(), channel: channel.to_owned() };
            let entry = match super::check(&self.client, &release, &self.platform, None).await {
                Ok(Some(entry)) => entry,
                Ok(None) => return Err("o índice não trouxe pacote".into()),
                Err(UpdateError::NoPlatform(p)) => return Ok(Fetched::NoPlatform(format!("o índice não tem pacote para {p}; a máquina segue no motor git"))),
                Err(e) => return Err(e.to_string()),
            };
            let dir = super::prepare(&self.client, &release, &entry, layout, self.deadline).await.map_err(|e| e.to_string())?;
            let manifest = Manifest::parse(&std::fs::read(dir.join(hangar_package::MANIFEST_FILE)).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            let mut notes = Vec::new();
            // Escolha ilegível: a tela fica ligada (o padrão), e a leitura que falhou fica na nota.
            let web_ui = crate::ui::enabled(&self.home).unwrap_or_else(|e| {
                tracing::warn!(code = "update_web_ui_unreadable", "migrate: escolha da tela web ilegível, segue ligada: {e}");
                notes.push(format!("a escolha da tela web (~/.hangar/web-ui.json) está ilegível ({e}); a tela segue ligada"));
                true
            });
            if let Some(key) = manifest.dist_key.as_deref() && web_ui
                && let Err(e) = crate::ui::fetch(key, &layout.hangar.join("ui")).await {
                notes.push(format!("a tela web não foi baixada: {e}"));
            }
            Ok(Fetched::Version { dir, manifest, notes })
        })
    }
}

fn label(mode: Mode) -> &'static str {
    match mode { Mode::Package => "pacote", Mode::Developer => "modo desenvolvedor", Mode::NotMigrated => "motor git, sem migrar" }
}

/// Linux: este processo está no cgroup da unit do backend (o `systemctl stop` o mataria).
#[cfg(target_os = "linux")]
pub(crate) fn in_service_group() -> bool {
    std::fs::read_to_string("/proc/self/cgroup").is_ok_and(|c| c.contains("hangar-backend.service"))
}

/// Windows: está num Job que mata tudo ao fechar E que tem o backend dentro (o do lançador do
/// pacote). Só o primeiro não basta: o OpenSSH põe cada sessão num Job assim, e o da tarefa
/// agendada não mata ao fechar (o `Restart-HangarTask` encerra só os processos do backend).
/// Job ilegível não recusa: a migração da máquina sem lançador (motor `git`) não pode travar nisso.
#[cfg(windows)]
pub(crate) fn in_service_group() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        IsProcessInJob, JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let mut inside = 0;
        if IsProcessInJob(GetCurrentProcess(), std::ptr::null_mut(), &mut inside) == 0 || inside == 0 { return false; }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        // Handle nulo: o Job do próprio processo.
        let read = QueryInformationJobObject(std::ptr::null_mut(), JobObjectExtendedLimitInformation,
            &mut info as *mut _ as *mut std::ffi::c_void, std::mem::size_of_val(&info) as u32, std::ptr::null_mut());
        if read == 0 || info.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE == 0 { return false; }
        // Lista de pids: dois u32 de cabeçalho (um usize, no x64) e os pids, um usize cada.
        let mut list = vec![0usize; 1026];
        let read = QueryInformationJobObject(std::ptr::null_mut(), JobObjectBasicProcessIdList,
            list.as_mut_ptr() as *mut std::ffi::c_void, (list.len() * std::mem::size_of::<usize>()) as u32, std::ptr::null_mut());
        if read == 0 { return false; }
        let count = (list[0] >> 32) as usize;
        let me = GetCurrentProcessId() as usize;
        list[1..].iter().take(count.min(list.len() - 1)).filter(|&&pid| pid != me).any(|&pid| {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32);
            if process.is_null() { return false; }
            let mut name = [0u16; 1024];
            let mut size = name.len() as u32;
            let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, name.as_mut_ptr(), &mut size) != 0;
            CloseHandle(process);
            let exe = String::from_utf16_lossy(&name[..size as usize]).to_lowercase();
            let file = exe.rsplit('\\').next().unwrap_or_default();
            ok && (file.starts_with("python") || file == "hangar-server.exe")
        })
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) fn in_service_group() -> bool { false }

/// SIGTERM ou SIGINT (Unix), Ctrl-Break ou Ctrl-C (Windows). Registrado já na chamada, antes de a
/// migração começar; sem registro, nunca dispara.
fn interrupted() -> Pin<Box<dyn Future<Output = ()> + Send>> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) {
            (Ok(mut term), Ok(mut int)) => Box::pin(async move { tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} } }),
            _ => Box::pin(std::future::pending()),
        }
    }
    #[cfg(windows)]
    {
        match (tokio::signal::windows::ctrl_break(), tokio::signal::windows::ctrl_c()) {
            (Ok(mut brk), Ok(mut c)) => Box::pin(async move { tokio::select! { _ = brk.recv() => {}, _ = c.recv() => {} } }),
            _ => Box::pin(std::future::pending()),
        }
    }
}

pub(crate) fn is_checkout(dir: &Path) -> bool {
    dir.join(".git").exists()
        && (dir.join("crates").join("hangar-server").join("Cargo.toml").is_file()
            || dir.join("backend").join("app").is_dir())
}

/// `hangar-server migrate-package …`: `args` sem o nome do programa nem o subcomando.
pub fn cli(args: &[String]) -> ExitCode {
    match run(args) {
        Ok(lines) => { for line in lines { println!("{line}"); } ExitCode::SUCCESS }
        Err((2, usage)) => { eprintln!("{usage}"); ExitCode::from(2) }
        // O motor `git` mostra a linha marcada como o motivo do passo.
        Err((code, e)) => { println!("##HANGAR-FALHA## {e}"); ExitCode::from(code) }
    }
}

/// O `migrate-package` sem imprimir: as linhas do resultado, ou `(código de saída, motivo)`. Cria o
/// próprio runtime: quem chama de dentro de um (o executor) chama numa thread comum.
pub fn run(args: &[String]) -> Result<Vec<String>, (u8, String)> {
    let usage = "uso: hangar-server migrate-package [--dry-run] [--undo] [--checkout <pasta>]";
    let (mut dry_run, mut undo_it, mut checkout) = (false, false, None);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--dry-run" => dry_run = true,
            "--undo" => undo_it = true,
            "--checkout" => match it.next() { Some(dir) => checkout = Some(PathBuf::from(dir)), None => return Err((2, usage.to_owned())) },
            _ => return Err((2, usage.to_owned())),
        }
    }
    let env = crate::accounts::environment::AccountEnvironment::capture();
    let home = env.home.clone();
    let checkout = checkout.or_else(|| std::env::current_dir().ok().filter(|d| is_checkout(d)))
        .or_else(|| {
            let read = read_record(&home.join(".hangar").join(MARKER)).or_else(|| read_record(&home.join(".hangar").join(PARTIAL)));
            read.map(|r| r.checkout)
        })
        .or_else(|| hangar_core::install_root::noted_root(&home))
        .filter(|d| is_checkout(d));
    let Some(checkout) = checkout else {
        return Err((2, "##HANGAR-FALHA## não achei o checkout do Hangar; rode de dentro dele ou passe --checkout".to_owned()));
    };
    let windows = cfg!(windows);
    let var = |k: &str| env.base.get(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut codex_homes: Vec<PathBuf> = var("CODEX_HOME").into_iter().collect();
    codex_homes.extend(std::fs::read_dir(&home).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n == ".codex" || n.starts_with(".codex-")) && p.join("hooks.json").is_file()));
    codex_homes.dedup();
    let launcher_source = std::env::current_exe().and_then(|exe| super::executor::executor_path(&exe)).unwrap_or_default();
    let runner = std::sync::Arc::new(super::ShellRunner { timeout: Duration::from_secs(180) });
    let probe = Machine {
        home: home.clone(), checkout: checkout.clone(), windows,
        systemd_dir: var("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")).join("systemd").join("user"),
        tasks_dir: windows.then(|| var("LOCALAPPDATA").map(|d| d.join("hangar"))).flatten(),
        kimi_home: var("KIMI_CODE_HOME").unwrap_or_else(|| home.join(".kimi-code")),
        codex_homes, launcher_source, in_service_group: in_service_group(), state_dir: super::state_dir(&env.claude_base),
        service: &Unused, fetcher: &Unused,
        // A prova cabe no prazo do passo do motor `git` (600 s), com o download antes dela.
        settings: Settings { download_deadline: Duration::from_secs(300), ..Settings::default() },
    };
    let port = probe.env_port("CP_PORT").map_err(|e| (1, e))?.unwrap_or(8765);
    let service = SystemService { runner, windows, checkout, port, home: home.clone() };
    let client = crate::http_client().build().map_err(|e| (1, format!("cliente http: {e}")))?;
    let fetcher = ReleaseFetcher { client, platform: super::platform(), home: home.clone(), deadline: probe.settings.download_deadline,
        base_url: super::RELEASE_BASE.to_owned() };
    let machine = Machine { service: &service, fetcher: &fetcher, ..probe };
    let health = super::HttpHealth::new(&format!("http://127.0.0.1:{port}"));
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(|e| (1, format!("runtime: {e}")))?;
    let result = if undo_it {
        runtime.block_on(undo(&machine, &health)).map(|()| vec!["migração desfeita: tudo aponta de novo para o checkout".to_owned()])
    } else {
        runtime.block_on(async { migrate_until(&machine, &health, dry_run, interrupted()).await }).map(|outcome| match outcome {
            Outcome::DryRun(lines) => lines,
            Outcome::Migrated(mode) => std::iter::once(format!("migrada para o {}; marca em {}", label(mode), machine.marker().display()))
                .chain(read_record(&machine.marker()).map(|r| r.notes).unwrap_or_default().into_iter().map(|note| format!("aviso: {note}")))
                .collect(),
            Outcome::AlreadyMigrated(mode) => vec![format!("já migrada ({}); nada a fazer", label(mode))],
            Outcome::NotMigrated(reason) => vec![format!("não migrada: {reason}")],
        })
    };
    result.map_err(|e| (1, e))
}

/// Lugar de serviço e download antes de o `cli` montar os reais (só lê caminhos).
struct Unused;

impl Service for Unused {
    fn stop(&self, _why: RestartIntent) -> Result<(), String> { Err("sem serviço".into()) }
    fn start(&self) -> Result<(), String> { Err("sem serviço".into()) }
    fn front(&self, _on: bool) -> Result<(), String> { Err("sem serviço".into()) }
}

impl Fetcher for Unused {
    fn fetch<'a>(&'a self, _layout: &'a Layout, _channel: &'a str) -> Pin<Box<dyn Future<Output = Result<Fetched, String>> + Send + 'a>> {
        Box::pin(async { Err("sem download".into()) })
    }
}

// A caixa de teste monta a máquina Linux (unit do systemd, links em ~/.local/bin); o Windows se prova na VM.
#[cfg(all(test, unix))]
mod tests;
