//! A página que o agente deixou na cópia: conferida e guardada com o registro, porque a cópia sai no fim da execução.
use std::fs::File;
use std::io::{self, Read as _};
use std::path::Path;

use hangar_pages::theme::MEMORY_STORAGE;
use serde_json::json;

use crate::copy::io_error;
use crate::error::ExecError;
use crate::record::{self, Artifact, GRADED, graded};

/// O arquivo pedido ao agente, na raiz da cópia.
const PAGE: &str = "index.html";
/// O nome dela na pasta da execução.
pub(crate) const PAGE_FILE: &str = "page.html";
const MAX_BYTES: u64 = 5 * 1024 * 1024;

const CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; form-action 'none'; base-uri 'none'";

/// Por que a página não entra na votação.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PageError {
    #[error("o agente não deixou um {} na raiz da pasta", PAGE)]
    Missing,
    #[error("{} não é um arquivo comum (é uma pasta ou um atalho)", PAGE)]
    NotFile,
    #[error("{} passa de {} MiB", PAGE, MAX_BYTES / 1024 / 1024)]
    TooLarge,
    #[error("{} não é uma página HTML em UTF-8", PAGE)]
    NotHtml,
    /// O agente ainda pode escrever na cópia: a página lida agora não seria a final.
    #[error("a sessão não fechou com certeza; a página espera o fim da rodada")]
    Unclosed,
    /// A bancada não leu ou não gravou: não é culpa do agente.
    #[error(transparent)]
    Io(#[from] ExecError),
}

impl PageError {
    /// O status e o código do motivo no registro de quem terminou em `end`. O fim anormal explica mais que a página que
    /// falta, e fica no lugar dela.
    pub(crate) fn outcome<'a>(&self, end: &'a str) -> (&'a str, Option<&'static str>) {
        let reason = match self {
            Self::Unclosed => return ("page_error", Some("session_not_closed")),
            Self::Io(_) => return ("setup_error", None),
            Self::Missing => "page_missing",
            Self::NotFile => "page_not_file",
            Self::TooLarge => "page_too_large",
            Self::NotHtml => "page_not_html",
        };
        if graded(end) { ("page_error", Some(reason)) } else { (end, None) }
    }
}

/// Se a cópia tem uma página que ainda pode ser guardada: a que hoje não serve não segura quem parou no limite. Bloqueia.
pub(crate) fn left(copy: &Path) -> bool {
    matches!(read(copy), Ok(_) | Err(PageError::Io(_)))
}

/// Se o registro ainda espera a página, que só existe na cópia. O que não se lê também espera: dar por terminado perderia
/// a página. Bloqueia.
pub(crate) fn waits(exec_dir: &Path) -> bool {
    let path = exec_dir.join("record.json");
    match record::read_run_value(&path) {
        Ok(saved) => saved["pending_status"].is_string(),
        Err(_) => !std::fs::symlink_metadata(&path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound),
    }
}

/// O que a coleta do fim da rodada mudou no registro.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Late {
    pub status: &'static str,
    /// Por que a página não serviu.
    pub error: Option<String>,
}

/// Os status de quem pode ficar à espera da página.
fn ended(status: &str) -> Option<&'static str> {
    GRADED.into_iter().chain(["account_limit", "agent_error"]).find(|known| *known == status)
}

/// A página de quem foi registrado com a sessão sem fechar: ela fechou, e a cópia não muda mais. Registro que não espera
/// página fica como está. Bloqueia.
///
/// # Errors
///
/// `record.json` que não lê ou não grava, ou a cópia que não lê.
pub(crate) fn collect_late(copy: &Path, exec_dir: &Path) -> Result<Option<Late>, String> {
    let path = exec_dir.join("record.json");
    // A rodada interrompida antes do registro: a retomada refaz a execução.
    if !path.is_file() {
        return Ok(None);
    }
    let mut saved = record::read_run_value(&path)?;
    let Some(pending) = saved["pending_status"].as_str() else { return Ok(None) };
    let end = ended(pending).ok_or_else(|| format!("{}: pending_status desconhecido: {pending}", path.display()))?;
    let invalid = saved["pending_reason"].as_str().map(str::to_owned);
    let (late, reason, artifact) = match collect(copy, exec_dir) {
        Ok(artifact) => (Late { status: if invalid.is_some() { "invalid" } else { end }, error: None }, invalid, Some(artifact)),
        // O registro continua dizendo que a sessão não fechou: não ler a cópia não é culpa do agente.
        Err(PageError::Io(error)) => return Err(error.to_string()),
        Err(error) => {
            let (status, reason) = error.outcome(end);
            (Late { status, error: Some(error.to_string()) }, reason.map(str::to_owned), None)
        }
    };
    saved["status"] = json!(late.status);
    saved["invalid_reason"] = json!(reason);
    if let Some(fields) = saved.as_object_mut() {
        fields.remove("pending_status");
        fields.remove("pending_reason");
        if let Some(artifact) = artifact {
            fields.insert("artifact".to_owned(), json!(artifact));
        }
    }
    let bytes = serde_json::to_vec_pretty(&saved).map_err(|error| error.to_string())?;
    hangar_core::fs::atomic_write(&path, &bytes).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(Some(late))
}

/// Copia o `index.html` de `copy` para `exec_dir`. Bloqueia; a sessão do agente já precisa ter fechado.
///
/// # Errors
///
/// O motivo de a página não servir, ou a leitura ou gravação que falhou.
pub(crate) fn collect(copy: &Path, exec_dir: &Path) -> Result<Artifact, PageError> {
    let bytes = read(copy)?;
    let target = exec_dir.join(PAGE_FILE);
    hangar_core::fs::atomic_write(&target, &bytes).map_err(|source| io_error(&target, source))?;
    Ok(Artifact { kind: "page", file: PAGE_FILE, bytes: bytes.len() as u64 })
}

/// O `index.html` da cópia, se serve de página.
fn read(copy: &Path) -> Result<Vec<u8>, PageError> {
    // Disco desmontado ou cópia apagada por fora: não é o agente que deixou de entregar.
    std::fs::metadata(copy).map_err(|source| io_error(copy, source))?;
    let path = copy.join(PAGE);
    let mut bytes = Vec::new();
    open_regular(&path)?.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|source| io_error(&path, source))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(PageError::TooLarge);
    }
    if !std::str::from_utf8(&bytes).is_ok_and(looks_like_html) {
        return Err(PageError::NotHtml);
    }
    Ok(bytes)
}

/// Um atalho levaria a página de outro lugar da máquina: o caminho precisa ser arquivo comum antes de abrir, e o que
/// abriu precisa ser o mesmo.
fn open_regular(path: &Path) -> Result<File, PageError> {
    let listed = match std::fs::symlink_metadata(path) {
        Ok(listed) => listed,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(PageError::Missing),
        Err(source) => return Err(io_error(path, source).into()),
    };
    if !listed.is_file() {
        return Err(PageError::NotFile);
    }
    let file = hangar_core::fs::retry_while_held(|| File::open(path)).map_err(|source| io_error(path, source))?;
    let opened = file.metadata().map_err(|source| io_error(path, source))?;
    if !opened.is_file() || !same_entry(&listed, &opened) {
        return Err(PageError::NotFile);
    }
    Ok(file)
}

#[cfg(unix)]
fn same_entry(listed: &std::fs::Metadata, opened: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    (listed.dev(), listed.ino()) == (opened.dev(), opened.ino())
}

#[cfg(not(unix))]
fn same_entry(_listed: &std::fs::Metadata, _opened: &std::fs::Metadata) -> bool {
    true
}

fn looks_like_html(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    ["<!doctype html", "<html", "<head", "<body"].iter().any(|mark| text.contains(mark))
}

/// A página como a votação a abre: a trava de rede e a memória no lugar do armazenamento, que a origem isolada recusa,
/// vêm antes de tudo o que é do agente. O doctype vai na frente porque só o primeiro vale: depois da trava, a página
/// abriria no modo de compatibilidade.
pub(crate) fn served(html: &str) -> String {
    // O BOM no meio do texto abriria o corpo antes da cabeça da página.
    let html = html.trim_start_matches('\u{feff}');
    format!("<!doctype html><meta http-equiv=\"Content-Security-Policy\" content=\"{CSP}\"><script>(()=>{{{MEMORY_STORAGE}}})()</script>{html}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reason(copy: &Path, exec_dir: &Path) -> &'static str {
        let error = collect(copy, exec_dir).unwrap_err();
        assert!(!exec_dir.join(PAGE_FILE).exists(), "nada fica guardado");
        assert_eq!(error.outcome("agent_error"), ("agent_error", None), "o fim anormal vence o motivo da página");
        let (status, reason) = error.outcome("ok");
        assert_eq!(status, "page_error", "{error}");
        reason.unwrap()
    }

    #[test]
    fn each_bad_page_has_its_own_reason_and_a_good_one_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (copy, exec_dir) = (dir.path().join("copy"), dir.path().join("exec"));
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::create_dir_all(&exec_dir).unwrap();
        let page = copy.join(PAGE);
        assert_eq!(reason(&copy, &exec_dir), "page_missing");
        std::fs::create_dir(&page).unwrap();
        assert_eq!(reason(&copy, &exec_dir), "page_not_file");
        std::fs::remove_dir(&page).unwrap();
        #[cfg(unix)]
        {
            let outside = dir.path().join("fora.html");
            std::fs::write(&outside, "<!doctype html><p>de fora</p>").unwrap();
            std::os::unix::fs::symlink(&outside, &page).unwrap();
            assert_eq!(reason(&copy, &exec_dir), "page_not_file");
            std::fs::remove_file(&page).unwrap();
        }
        let mut large = b"<!doctype html>".to_vec();
        large.resize(usize::try_from(MAX_BYTES).unwrap() + 1, b' ');
        for (bytes, expected) in [(Vec::new(), "page_not_html"), (b"so texto".to_vec(), "page_not_html"), (b"<html>\xff\xfe</html>".to_vec(), "page_not_html"), (large.clone(), "page_too_large")] {
            std::fs::write(&page, bytes).unwrap();
            assert_eq!(reason(&copy, &exec_dir), expected);
        }

        large.pop();
        std::fs::write(&page, &large).unwrap();
        let artifact = collect(&copy, &exec_dir).unwrap();
        assert_eq!((artifact.file, artifact.bytes), (PAGE_FILE, MAX_BYTES), "o tamanho do limite ainda entra");
        assert_eq!(std::fs::read(exec_dir.join(PAGE_FILE)).unwrap(), large);
    }

    #[test]
    fn the_policy_and_the_storage_come_before_anything_from_the_page() {
        let own = "<!-- nota -->\n<!DOCTYPE HTML><html><head><meta http-equiv=\"Content-Security-Policy\" content=\"default-src *\"></head></html>";
        for (html, page) in [(format!("\u{feff}{own}"), own), ("<p>solta</p>".to_owned(), "<p>solta</p>")] {
            let out = served(&html);
            let policy = out.find(CSP).unwrap();
            let storage = out.find("\"localStorage\"").unwrap();
            assert!(out.starts_with("<!doctype html><meta http-equiv=\"Content-Security-Policy\""), "{out}");
            assert!(out.ends_with(page), "a página sai inteira, sem o BOM");
            assert!(policy < storage && storage < out.len() - page.len(), "{out}");
        }
    }

    #[test]
    fn a_page_registered_before_the_session_closed_is_collected_later_once() {
        let dir = tempfile::tempdir().unwrap();
        let (copy, exec_dir) = (dir.path().join("copy"), dir.path().join("exec"));
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::create_dir_all(&exec_dir).unwrap();
        let path = exec_dir.join("record.json");
        let pending = json!({"status": "page_error", "invalid_reason": "session_not_closed", "pending_status": "timeout"});
        std::fs::write(&path, pending.to_string()).unwrap();
        assert!(collect_late(&dir.path().join("sumiu"), &exec_dir).is_err());
        assert!(waits(&exec_dir), "a cópia que não está lá não vira página que o agente não fez");
        collect_late(&copy, &exec_dir).unwrap();
        assert_eq!(record::read_run_value(&path).unwrap(), json!({"status": "page_error", "invalid_reason": "page_missing"}));

        std::fs::write(&path, pending.to_string()).unwrap();
        std::fs::write(copy.join(PAGE), "<!doctype html><p>oi</p>").unwrap();
        // Uma pasta no lugar do arquivo faz a gravação falhar em qualquer sistema.
        std::fs::create_dir_all(exec_dir.join(PAGE_FILE).join("ocupada")).unwrap();
        assert!(collect_late(&copy, &exec_dir).is_err());
        assert!(waits(&exec_dir), "a falha ao guardar não tira a página da espera");
        std::fs::remove_dir_all(exec_dir.join(PAGE_FILE)).unwrap();
        collect_late(&copy, &exec_dir).unwrap();
        assert!(!waits(&exec_dir));
        let saved = record::read_run_value(&path).unwrap();
        assert_eq!((&saved["status"], &saved["invalid_reason"], &saved["artifact"]["file"]), (&json!("timeout"), &json!(null), &json!(PAGE_FILE)));
        std::fs::remove_file(copy.join(PAGE)).unwrap();
        collect_late(&copy, &exec_dir).unwrap();
        assert_eq!(record::read_run_value(&path).unwrap(), saved, "a segunda passada não mexe");

        std::fs::write(&path, "{\"status\": ").unwrap();
        assert!(waits(&exec_dir) && collect_late(&copy, &exec_dir).is_err(), "o registro que não se lê não vira rodada terminada");
        std::fs::remove_file(&path).unwrap();
        assert!(!waits(&exec_dir));
    }

    /// O esforço pedido que não rodou invalida também a execução cuja página só chegou no fim.
    #[test]
    fn a_late_page_keeps_the_reason_that_invalidates_its_execution() {
        let dir = tempfile::tempdir().unwrap();
        let (copy, exec_dir) = (dir.path().join("copy"), dir.path().join("exec"));
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::create_dir_all(&exec_dir).unwrap();
        let path = exec_dir.join("record.json");
        let pending = json!({"status": "page_error", "invalid_reason": "session_not_closed", "pending_status": "ok", "pending_reason": "effort_not_applied"});
        std::fs::write(&path, pending.to_string()).unwrap();
        std::fs::write(copy.join(PAGE), "<!doctype html><p>oi</p>").unwrap();
        assert_eq!(collect_late(&copy, &exec_dir).unwrap(), Some(Late { status: "invalid", error: None }));
        let saved = record::read_run_value(&path).unwrap();
        assert_eq!((&saved["status"], &saved["invalid_reason"], saved.get("pending_reason")), (&json!("invalid"), &json!("effort_not_applied"), None));

        std::fs::write(&path, pending.to_string()).unwrap();
        std::fs::remove_file(copy.join(PAGE)).unwrap();
        let late = collect_late(&copy, &exec_dir).unwrap().unwrap();
        assert_eq!((late.status, late.error.is_some()), ("page_error", true));
        assert_eq!(record::read_run_value(&path).unwrap()["invalid_reason"], "page_missing");
    }

    /// Um arquivo que não é página não conta como página a guardar: quem parou no limite pausa em vez de ficar sem ela.
    #[test]
    fn only_a_page_that_can_still_be_kept_counts_as_left() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!left(dir.path()));
        std::fs::write(dir.path().join(PAGE), "rascunho").unwrap();
        assert!(!left(dir.path()));
        std::fs::write(dir.path().join(PAGE), "<!doctype html><p>oi</p>").unwrap();
        assert!(left(dir.path()));
        assert!(left(&dir.path().join("sumiu")), "a cópia que não se lê ainda pode ter uma");
    }
}
