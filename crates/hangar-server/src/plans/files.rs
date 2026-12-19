//! Escrita nos planos do usuário: pin, marcar step e arquivar. O arquivo é do usuário e está
//! versionado: marcar troca um byte, arquivar move sem sobrescrever, e toda falha volta com texto.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::list::plan::{blank_fences, pin_path, read_pin, safe_stem, PlanDirs, STEP_RE};

/// Para onde vai o plano encerrado: subpasta da própria pasta de planos, que a descoberta não lê.
pub const DONE_DIR: &str = "feitos";

/// Falha de escrita; o texto vai ao parâmetro `erro` do envelope.
#[derive(Debug, PartialEq)]
pub struct WriteError(pub String);

impl From<std::io::Error> for WriteError {
    fn from(e: std::io::Error) -> Self { WriteError(e.to_string()) }
}

/// Serializa o ler-alterar-gravar: celular e desktop marcando na mesma sessão liam o mesmo texto
/// e o segundo regravava por cima do primeiro. A seção crítica é ler um `.md` e trocar um byte.
static WRITE: Mutex<()> = Mutex::new(());

/// Fixa o plano do repositório, ou solta com `None`. Os outros lugares onde `read_pin` acharia um pin
/// são limpos: um pin velho voltaria a valer quando o novo deixasse de apontar para um plano.
pub fn write_pin(dirs: &PlanDirs, stem: Option<&str>) -> Result<(), WriteError> {
    let kept = pin_path(dirs.first());
    if let Some(stem) = stem {
        fs::write(&kept, format!("{stem}\n"))?;
    }
    for path in dirs.dirs.iter().map(|d| pin_path(d)).filter(|p| stem.is_none() || *p != kept) {
        match fs::remove_file(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            // Ao soltar, o pin que fica ainda vale: falha. Ao fixar, o novo já vence a leitura: só avisa.
            Err(e) if stem.is_none() => return Err(e.into()),
            Err(e) => tracing::warn!(code = "plan_pin_cleanup_failed", kind = ?e.kind(), "pin novo gravado, o antigo ficou"),
            Ok(()) => {}
        }
    }
    Ok(())
}

/// O `.md` de `stem` na pasta que o tem (ou na primeira); stem com separador nunca vira caminho.
pub fn plan_path(dirs: &PlanDirs, stem: &str) -> Result<PathBuf, WriteError> {
    if !safe_stem(stem) {
        return Err(WriteError(format!("nome de plano inválido: {stem}")));
    }
    Ok(dirs.find(stem).unwrap_or_else(|| dirs.first().join(format!("{stem}.md"))))
}

/// Marca ou desmarca o step `idx` (ordem do documento). Grava um byte: o resto do arquivo sai
/// igual, sem reformatar o markdown versionado do usuário.
pub fn mark_step(path: &Path, idx: i64, done: bool) -> Result<(), WriteError> {
    let _guard = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let raw = fs::read(path)?;
    // A leitura volta ao disco: gravar U+FFFD apagaria o byte original.
    if std::str::from_utf8(&raw).is_err() {
        return Err(WriteError("o plano não está em UTF-8".into()));
    }
    // Mesma neutralização de bloco cercado da leitura, preservando offsets: um step de exemplo
    // dentro de ``` não entra no índice.
    let mut clean = raw.clone();
    blank_fences(&mut clean);
    let marks: Vec<usize> = STEP_RE.captures_iter(&clean).filter_map(|c| c.get(1).map(|m| m.start())).collect();
    let Some(&pos) = usize::try_from(idx).ok().and_then(|i| marks.get(i)) else {
        return Err(WriteError(format!("step {idx} não existe (o plano tem {})", marks.len())));
    };
    if !matches!(raw[pos], b' ' | b'x' | b'X') {
        return Err(WriteError("o plano mudou no disco — recarregue antes de marcar".into()));
    }
    let mut updated = raw;
    updated[pos] = if done { b'x' } else { b' ' };
    // Um temporário por vez neste processo (a trava acima); o pid separa os processos.
    let temp = PathBuf::from(format!("{}.{}.tmp", path.display(), std::process::id()));
    let written = fs::write(&temp, &updated).and_then(|()| crate::runtime::queue::replace(&temp, path));
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    Ok(written?)
}

/// Move `<stem>.md` e o `.html` irmão para `feitos/` da pasta onde estão; devolve o que moveu. Mover,
/// não apagar: o plano é o registro do que foi feito. O nome repetido sai de todas as pastas, senão a
/// cópia que sobrou voltaria a ser eleita. Tudo ou nada: as colisões são conferidas antes.
pub fn archive(dirs: &PlanDirs, stem: &str) -> Result<Vec<String>, WriteError> {
    plan_path(dirs, stem)?;
    let moves: Vec<(PathBuf, PathBuf, String)> = dirs.dirs.iter()
        .filter(|root| root.join(format!("{stem}.md")).is_file())
        .flat_map(|root| [".md", ".html"].into_iter().map(move |ext| (root, format!("{stem}{ext}"))))
        .filter(|(root, name)| root.join(name).is_file())
        .map(|(root, name)| (root.join(&name), root.join(DONE_DIR).join(&name), name))
        .collect();
    if moves.is_empty() {
        return Err(WriteError(format!("plano não encontrado: {stem}")));
    }
    // Antes de mover: depois, o pin já não reconhece o stem e ficaria morto no disco.
    let was_pinned = read_pin(dirs).as_deref() == Some(stem);
    if let Some((_, _, taken)) = moves.iter().find(|(_, to, _)| to.exists()) {
        return Err(WriteError(format!("já existe {taken} em {DONE_DIR}/")));
    }
    // Toda pasta de destino antes do primeiro movimento: falhar no meio deixaria o plano dividido.
    for done in moves.iter().filter_map(|(_, to, _)| to.parent()) {
        fs::create_dir_all(done)?;
    }
    let mut moved = Vec::new();
    for (from, to, name) in moves {
        if let Err(e) = crate::runtime::queue::replace(&from, &to) {
            // Diz o que já saiu: sem isso a pessoa tenta de novo e lê "plano não encontrado".
            return Err(WriteError(if moved.is_empty() { e.to_string() } else { format!("moveu {} e falhou em {name}: {e}", moved.join(", ")) }));
        }
        moved.push(name);
    }
    if was_pinned && let Err(e) = write_pin(dirs, None) {
        // O pin morto é inofensivo (a leitura o descarta); não desfaz o arquivamento feito.
        tracing::warn!(code = "plan_pin_release_failed", error = %e.0, "plano arquivado, pin não solto");
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::list::plan::plans_dirs;

    const PLAN: &str = "### Task 1: X\n\n```md\n- [x] **Step 9: exemplo**\n```\n- [ ] **Step 1: a**\n- [ ] **Step 2: b**\n";

    fn repo() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let plans = dir.path().join("docs/superpowers/plans");
        fs::create_dir_all(&plans).unwrap();
        fs::create_dir_all(dir.path().join(".git")).unwrap();
        (dir, plans)
    }

    fn plan(plans: &Path, stem: &str, body: &str) -> PathBuf {
        let p = plans.join(format!("{stem}.md"));
        fs::write(&p, body).unwrap();
        p
    }

    #[test]
    fn marking_changes_only_the_checkbox_and_fences_do_not_count() {
        let (_d, plans) = repo();
        let p = plan(&plans, "2026-07-01-p", PLAN);
        mark_step(&p, 0, true).unwrap();
        mark_step(&p, 1, true).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), PLAN.replace("- [ ] **Step 1", "- [x] **Step 1").replace("- [ ] **Step 2", "- [x] **Step 2"));
        mark_step(&p, 0, false).unwrap();
        assert!(fs::read_to_string(&p).unwrap().contains("- [ ] **Step 1: a**"));
        assert!(fs::read_dir(&plans).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".tmp")), "sem temporário largado");
    }

    #[test]
    fn marking_out_of_range_or_a_non_utf8_plan_refuses_without_writing() {
        let (_d, plans) = repo();
        let p = plan(&plans, "2026-07-01-p", PLAN);
        assert_eq!(mark_step(&p, 99, true), Err(WriteError("step 99 não existe (o plano tem 2)".into())));
        assert_eq!(mark_step(&p, -1, true), Err(WriteError("step -1 não existe (o plano tem 2)".into())));
        let mut bytes = PLAN.as_bytes().to_vec();
        bytes.extend_from_slice(b"\xff\n");
        fs::write(&p, &bytes).unwrap();
        assert_eq!(mark_step(&p, 0, true), Err(WriteError("o plano não está em UTF-8".into())));
        assert_eq!(fs::read(&p).unwrap(), bytes);
        assert!(mark_step(&plans.join("sumiu.md"), 0, true).is_err());
    }

    #[test]
    fn concurrent_marks_never_undo_each_other() {
        let (_d, plans) = repo();
        let body: String = (0..8).map(|i| format!("- [ ] **Step {i}: s**\n")).collect();
        let p = plan(&plans, "2026-07-01-p", &body);
        let threads: Vec<_> = (0..8).map(|i| { let p = p.clone(); std::thread::spawn(move || mark_step(&p, i, true).unwrap()) }).collect();
        threads.into_iter().for_each(|t| t.join().unwrap());
        assert_eq!(fs::read_to_string(&p).unwrap().matches("- [x]").count(), 8);
    }

    #[test]
    fn pin_lives_in_git_or_beside_the_plans_and_none_removes_it() {
        let (d, plans) = repo();
        let dirs = plans_dirs(d.path()).unwrap();
        plan(&plans, "2026-07-01-p", PLAN);
        write_pin(&dirs, Some("2026-07-01-p")).unwrap();
        assert_eq!(fs::read_to_string(d.path().join(".git/cp-plan-pin")).unwrap(), "2026-07-01-p\n");
        assert_eq!(read_pin(&dirs).as_deref(), Some("2026-07-01-p"));
        write_pin(&dirs, None).unwrap();
        assert!(!d.path().join(".git/cp-plan-pin").exists());
        write_pin(&dirs, None).unwrap();
        let wt = tempfile::tempdir().unwrap();
        let wt_plans = wt.path().join("docs/superpowers/plans");
        fs::create_dir_all(&wt_plans).unwrap();
        fs::write(wt.path().join(".git"), "gitdir: x").unwrap();
        write_pin(&plans_dirs(wt.path()).unwrap(), Some("!none")).unwrap();
        assert_eq!(fs::read_to_string(wt_plans.join(".cp-plan-pin")).unwrap(), "!none\n");
        assert_eq!(pin_path(&wt_plans), wt_plans.join(".cp-plan-pin"));
        // Worktree dentro de outro repositório: o pin não sobe até o `.git/` de cima.
        let outer = tempfile::tempdir().unwrap();
        fs::create_dir_all(outer.path().join(".git")).unwrap();
        let inner = outer.path().join("wt");
        fs::create_dir_all(inner.join("docs/planos")).unwrap();
        fs::write(inner.join(".git"), "gitdir: x").unwrap();
        assert_eq!(pin_path(&inner.join("docs/planos")), inner.join("docs/planos/.cp-plan-pin"));
        // O pin de antes de `docs/planos` existir continua lido, e soltar apaga dos dois lugares.
        fs::create_dir_all(wt.path().join("docs/planos")).unwrap();
        let both = plans_dirs(wt.path()).unwrap();
        assert_eq!(read_pin(&both).as_deref(), Some("!none"));
        fs::write(wt.path().join("docs/planos/.cp-plan-pin"), "2026-07-09-sumiu\n").unwrap();
        assert_eq!(read_pin(&both).as_deref(), Some("!none"), "pin morto na primeira pasta não esconde o da segunda");
        write_pin(&both, None).unwrap();
        assert!(!wt_plans.join(".cp-plan-pin").exists());
        assert_eq!(read_pin(&both), None);
        // Fixar na pasta nova apaga o pin velho: senão ele voltaria quando o novo apontasse para nada.
        fs::write(wt_plans.join(".cp-plan-pin"), "!none\n").unwrap();
        plan(&wt.path().join("docs/planos"), "2026-07-03-r", PLAN);
        write_pin(&both, Some("2026-07-03-r")).unwrap();
        assert!(!wt_plans.join(".cp-plan-pin").exists());
        assert_eq!(read_pin(&both).as_deref(), Some("2026-07-03-r"));
    }

    #[test]
    fn stems_with_separators_never_become_paths() {
        let (d, _plans) = repo();
        let dirs = plans_dirs(d.path()).unwrap();
        for bad in ["../../../fora", "a/b", "a\\b", "..", ".", ""] {
            assert_eq!(plan_path(&dirs, bad), Err(WriteError(format!("nome de plano inválido: {bad}"))));
            assert!(archive(&dirs, bad).is_err());
        }
    }

    #[test]
    fn a_plan_of_the_superpowers_folder_is_marked_and_archived_where_it_lives() {
        let (d, legacy) = repo();
        let plans = d.path().join("docs/planos");
        fs::create_dir_all(&plans).unwrap();
        plan(&legacy, "2026-07-01-p", PLAN);
        let dirs = plans_dirs(d.path()).unwrap();
        assert_eq!(plan_path(&dirs, "2026-07-01-p").unwrap(), legacy.join("2026-07-01-p.md"));
        assert_eq!(archive(&dirs, "2026-07-01-p").unwrap(), ["2026-07-01-p.md"]);
        assert!(legacy.join("feitos/2026-07-01-p.md").is_file());
        assert!(!plans.join("feitos").exists());
        // Com o mesmo nome nas duas pastas, as duas cópias saem: a que sobrasse voltaria a ser eleita.
        plan(&legacy, "2026-07-02-q", PLAN);
        plan(&plans, "2026-07-02-q", PLAN);
        assert_eq!(archive(&dirs, "2026-07-02-q").unwrap(), ["2026-07-02-q.md", "2026-07-02-q.md"]);
        assert!(plans.join("feitos/2026-07-02-q.md").is_file() && legacy.join("feitos/2026-07-02-q.md").is_file());
        assert_eq!(dirs.find("2026-07-02-q"), None);
    }

    #[test]
    fn archiving_moves_md_and_html_and_releases_its_pin() {
        let (d, plans) = repo();
        plan(&plans, "2026-07-01-p", PLAN);
        fs::write(plans.join("2026-07-01-p.html"), "<p>").unwrap();
        let dirs = plans_dirs(d.path()).unwrap();
        write_pin(&dirs, Some("2026-07-01-p")).unwrap();
        assert_eq!(archive(&dirs, "2026-07-01-p").unwrap(), ["2026-07-01-p.md", "2026-07-01-p.html"]);
        assert!(plans.join("feitos/2026-07-01-p.md").is_file() && plans.join("feitos/2026-07-01-p.html").is_file());
        assert!(!plans.join("2026-07-01-p.md").exists());
        assert!(!d.path().join(".git/cp-plan-pin").exists(), "pin do plano arquivado solto");
        assert_eq!(archive(&dirs, "nada"), Err(WriteError("plano não encontrado: nada".into())));
    }

    #[test]
    fn archiving_is_all_or_nothing_and_never_overwrites_done_plans() {
        let (d, plans) = repo();
        plan(&plans, "2026-07-01-p", PLAN);
        fs::write(plans.join("2026-07-01-p.html"), "<p>").unwrap();
        fs::create_dir_all(plans.join("feitos")).unwrap();
        fs::write(plans.join("feitos/2026-07-01-p.html"), "antigo").unwrap();
        assert_eq!(archive(&plans_dirs(d.path()).unwrap(), "2026-07-01-p"), Err(WriteError("já existe 2026-07-01-p.html em feitos/".into())));
        assert!(plans.join("2026-07-01-p.md").is_file() && plans.join("2026-07-01-p.html").is_file());
        assert_eq!(fs::read_to_string(plans.join("feitos/2026-07-01-p.html")).unwrap(), "antigo");
    }
}
