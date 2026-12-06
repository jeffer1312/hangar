//! Contratos de resumo de execuções, contexto/promoção, `active_gid`, política de contas e
//! gravação otimista da orquestração.
//! Portados de `backend/tests/{test_orq,test_orq_context,test_orq_gid_por_sessao,test_orq_regras_ilegivel,test_orq_politica}.py`.

use hangar_server::orchestration::{self as orq, context as oc, policy, roles, runs};
use serde_json::{Value, json};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

// =========================================================================
// md::write conflict (de test_orq_md.py)
// =========================================================================

#[test]
fn md_write_detects_mtime_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("r.md");
    let mt = orq::write(&path, "a\n", None).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n");
    orq::write(&path, "b\n", Some(mt)).unwrap();
    let old = UNIX_EPOCH + Duration::from_secs(1);
    std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_modified(old).unwrap();
    let err = orq::write(&path, "c\n", Some(mt)).unwrap_err();
    assert!(err.contains("mudou desde"), "{err}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "b\n");
    let temps: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(temps.is_empty(), "temp file sobrou: {temps:?}");
}

// =========================================================================
// test_orq.py — listagem, detalhe, fichas e robustez de leitura
// =========================================================================

fn write_run_events(root: &Path, name: &str, lines: &[Value]) {
    let d = root.join(name);
    std::fs::create_dir_all(&d).unwrap();
    let body: String = lines.iter().map(|v| format!("{v}\n")).collect();
    std::fs::write(d.join("eventos.jsonl"), body).unwrap();
}

fn basic_run(gid: &str) -> Vec<Value> {
    vec![
        json!({"ts": "2026-08-22T09:00:00-03:00", "tipo": "execucao_inicio",
               "plano": "docs/superpowers/plans/p.md", "branch": "mobile-expo", "gid": gid}),
        json!({"ts": "2026-08-22T09:05:00-03:00", "tipo": "task_inicio", "task": 1,
               "titulo": "Ditado", "executor": "mx2-exec-t1", "par": "pi · muse-spark"}),
        json!({"ts": "2026-08-22T11:00:00-03:00", "tipo": "entrega", "task": 1, "rodada": 1}),
        json!({"ts": "2026-08-22T11:30:00-03:00", "tipo": "veredito", "task": 1, "rodada": 1,
               "resultado": "aprova", "sessao": "mx2-rev-t1", "commit": "aaa111"}),
        json!({"ts": "2026-08-22T12:00:00-03:00", "tipo": "execucao_fim", "resultado": "concluida"}),
    ]
}

#[test]
fn orq_lists_run_with_first_pass_approved_task() {
    let dir = tempfile::tempdir().unwrap();
    write_run_events(dir.path(), "2026-08-22-paridade", &basic_run("abc123"));
    let execs = runs::list_directory(dir.path());
    assert_eq!(execs.len(), 1);
    let e = &execs[0];
    assert_eq!(e["id"], "2026-08-22-paridade");
    assert_eq!(e["resultado"], "concluida");
    assert_eq!(e["aprovadas_primeira"], 1);
    assert_eq!(e["voltas"], 0);
    assert_eq!(e["tasks"][0]["par"], "pi · muse-spark");
    assert_eq!(e["tasks"][0]["rodadas"], 1);
}

#[test]
fn orq_devolvido_counts_roundtrip_and_clears_first_pass() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = basic_run("abc123");
    lines.insert(3, json!({"ts": "2026-08-22T10:00:00-03:00", "tipo": "veredito", "task": 1, "rodada": 1,
                           "resultado": "devolvido", "sessao": "mx2-rev-t1", "motivo": "prova fabricada"}));
    lines.insert(4, json!({"ts": "2026-08-22T10:40:00-03:00", "tipo": "entrega", "task": 1, "rodada": 2}));
    lines[5]["rodada"] = json!(2);
    write_run_events(dir.path(), "2026-08-22-paridade", &lines);
    let e = &runs::list_directory(dir.path())[0];
    assert_eq!(e["voltas"], 1);
    assert_eq!(e["aprovadas_primeira"], 0);
    assert_eq!(e["tasks"][0]["rodadas"], 2);
    assert_eq!(e["tasks"][0]["resultado"], "aprova");
}

#[test]
fn orq_unknown_round_and_wrong_field_types_are_safe() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = basic_run("abc123");
    lines[2].as_object_mut().unwrap().remove("rodada");
    lines[3].as_object_mut().unwrap().remove("rodada");
    write_run_events(dir.path(), "2026-08-22-no-round", &lines);
    let e = &runs::list_directory(dir.path())[0];
    assert_eq!(e["tasks"][0]["rodadas"], 0);
    assert_eq!(e["aprovadas_primeira"], 0);
    assert_eq!(e["tasks"][0]["resultado"], "aprova");

    let dir2 = tempfile::tempdir().unwrap();
    let mut lines2 = basic_run("abc123");
    lines2.push(json!({"ts": "2026-08-22T11:40:00-03:00", "tipo": "entrega", "task": "7", "rodada": null}));
    write_run_events(dir2.path(), "2026-08-22-bad-type", &lines2);
    let execs2 = runs::list_directory(dir2.path());
    assert_eq!(execs2.len(), 1);
    assert_eq!(execs2[0]["tasks"][0]["rodadas"], 1);
}

#[test]
fn orq_ignores_broken_lines_invalid_utf8_and_stat_errors() {
    let dir = tempfile::tempdir().unwrap();
    write_run_events(dir.path(), "2026-08-22-paridade", &basic_run("abc123"));
    std::fs::OpenOptions::new()
        .append(true)
        .open(dir.path().join("2026-08-22-paridade/eventos.jsonl"))
        .unwrap()
        .write_all(b"\n{json quebrado")
        .unwrap();
    write_run_events(dir.path(), "2026-08-16-so-lixo", &[]);
    std::fs::write(dir.path().join("2026-08-16-so-lixo/eventos.jsonl"), r#"{"tipo": "x"}"#).unwrap();

    let broken = dir.path().join("2026-08-23-truncada");
    std::fs::create_dir(&broken).unwrap();
    std::fs::write(broken.join("eventos.jsonl"), b"{\"ts\": \"t\", \"tipo\": \"task_inicio\", \"task\": 1, \"titulo\": \"caf\xc3").unwrap();

    let no_stat = dir.path().join("2026-08-24-sem-stat");
    std::fs::create_dir(&no_stat).unwrap();

    let execs = runs::list_directory_with(dir.path(), |path| {
        if path.file_name().is_some_and(|n| n == "2026-08-24-sem-stat") {
            Err(io::Error::other("stat negado"))
        } else {
            std::fs::metadata(path).map(|m| m.is_dir())
        }
    });
    let ids: Vec<&str> = execs.iter().map(|e| e["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["2026-08-22-paridade"]);
}

use std::io::Write;

#[test]
fn orq_run_level_events_ordering_detail_guards_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = basic_run("g1");
    lines.insert(2, json!({"ts": "2026-08-22T10:00:00-03:00", "tipo": "sessao_trocada",
                           "de": "mx2-exec-t1", "para": "mx2-exec-t1b", "motivo": "cota"}));
    write_run_events(dir.path(), "2026-08-22-a", &lines);
    write_run_events(dir.path(), "2026-08-23-b", &basic_run("g2"));

    let execs = runs::list_directory(dir.path());
    let ids: Vec<&str> = execs.iter().map(|e| e["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["2026-08-23-b", "2026-08-22-a"]);
    assert!(execs[1]["eventos_execucao"].as_array().unwrap().iter().any(|ev| ev["tipo"] == "sessao_trocada"));

    for bad in ["nao-existe", "../fora", "D:foo", "x\0y", ""] {
        assert!(runs::detail_directory(dir.path(), bad).is_none(), "{bad:?}");
    }

    // Sem fim -> viva; trabalho após fim reabre; último fim sem task depois vale.
    let dir2 = tempfile::tempdir().unwrap();
    let live = basic_run("g3");
    write_run_events(dir2.path(), "2026-08-25-viva", &live[..live.len() - 1]);
    let d_live = runs::detail_directory(dir2.path(), "2026-08-25-viva").unwrap();
    assert!(d_live["fim"].is_null() && d_live["resultado"].is_null());

    let mut reopened = basic_run("g4");
    reopened.push(json!({"ts": "2026-08-22T13:00:00-03:00", "tipo": "task_inicio", "task": 2,
                         "titulo": "Nova", "executor": "x", "par": "p"}));
    write_run_events(dir2.path(), "2026-08-22-reaberta", &reopened);
    let d_re = runs::detail_directory(dir2.path(), "2026-08-22-reaberta").unwrap();
    assert!(d_re["fim"].is_null() && d_re["resultado"].is_null());

    reopened.push(json!({"ts": "2026-08-22T14:00:00-03:00", "tipo": "execucao_fim", "resultado": "abortada"}));
    reopened.push(json!({"ts": "2026-08-22T14:05:00-03:00", "tipo": "sessao_trocada", "de": "a", "para": "b"}));
    write_run_events(dir2.path(), "2026-08-22-abortada", &reopened);
    let d_ab = runs::detail_directory(dir2.path(), "2026-08-22-abortada").unwrap();
    assert_eq!(d_ab["fim"], "2026-08-22T14:00:00-03:00");
    assert_eq!(d_ab["resultado"], "abortada");
}

#[test]
fn orq_cards_count_accepted_rejected_and_code_phase_only() {
    let dir = tempfile::tempdir().unwrap();
    write_run_events(dir.path(), "2026-08-22-a", &basic_run("g1"));
    let mut rejected = basic_run("g2");
    rejected[3]["resultado"] = json!("reprova");
    write_run_events(dir.path(), "2026-08-23-b", &rejected);
    let execs = runs::list_directory(dir.path());
    assert_eq!(
        runs::cards(&execs),
        vec![json!({"par": "pi · muse-spark", "aceitas": 1, "nao_aceitas": 1, "aprovadas_primeira": 1, "rodadas_media": 1.0})]
    );

    let dir2 = tempfile::tempdir().unwrap();
    let mut code_only = basic_run("g3");
    code_only.pop();
    code_only[2]["fase"] = json!("codigo");
    code_only[3]["fase"] = json!("codigo");
    write_run_events(dir2.path(), "2026-08-22-code", &code_only);
    let execs2 = runs::list_directory(dir2.path());
    assert!(execs2[0]["tasks"][0]["resultado"].is_null());
    assert!(execs2[0]["tasks"][0]["fim"].is_null());
    assert_eq!(execs2[0]["aprovadas_primeira"], 0);
    assert_eq!(runs::cards(&execs2)[0]["aceitas"], 0);

    let fake_home = Path::new("/tmp/hangar-home");
    assert_eq!(runs::root(fake_home), fake_home.join(".hangar/orq"));
}

// =========================================================================
// test_orq_context.py + test_orq_gid_por_sessao.py + test_orq_regras_ilegivel.py
// =========================================================================

struct CtxFixture {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    pair_dir: PathBuf,
}

impl CtxFixture {
    fn new(names: &[&str]) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let pair_dir = tmp.path().join("pair");
        std::fs::create_dir_all(home.join(".hangar/orq")).unwrap();
        std::fs::create_dir_all(&pair_dir).unwrap();
        let f = Self { _tmp: tmp, home, pair_dir };
        for n in names {
            f.identity(n, &format!("identity:{n}"), "initial");
        }
        f
    }

    fn identity(&self, name: &str, key: &str, session_id: &str) {
        let dir = self.home.join(".hangar/claude-headless");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{name}.json")), json!({"key": key, "session_id": session_id}).to_string()).unwrap();
    }

    fn orq_sidecar(&self, name: &str, gid: &str) -> PathBuf {
        let path = self.pair_dir.join(format!("{name}.json"));
        std::fs::write(&path, json!({"peers": [], "task": "mobile", "gid": gid, "harness": {}, "orq": true}).to_string()).unwrap();
        path
    }

    fn regras_path(&self, gid: &str) -> PathBuf {
        self.pair_dir.join(format!("regras-{gid}.md"))
    }

    fn archive_dir(&self) -> PathBuf {
        self.home.join(".hangar/pair-arquivo")
    }

    fn save(&self, name: &str) -> (oc::Context, f64) {
        let ctx = oc::resolve(&self.home, &self.pair_dir, name, "tmux").unwrap();
        let mut r = roles::Role {
            papel: "executor".into(),
            sessao: "mobile-t*".into(),
            provider: "codex".into(),
            conta: "chosen".into(),
            vez: "2".into(),
            headless: Some(true),
            abertura_extra: "--sem-jev".into(),
            ..Default::default()
        };
        let text = roles::write("", &r).unwrap();
        r.papel.clear();
        let mt = oc::write(&self.home, &self.pair_dir, &ctx, &text, 0.0).unwrap();
        (ctx, mt)
    }
}

#[test]
fn context_two_sessions_and_recreated_name_never_inherit_draft() {
    let f = CtxFixture::new(&["a", "b", "same"]);
    std::fs::write(f.regras_path("padrao"), "default").unwrap();
    let old_role = roles::Role {
        papel: "executor".into(), sessao: "a".into(), provider: "claude".into(),
        conta: "old".into(), modelo: "opus".into(), esforco: "high".into(),
        ..Default::default()
    };
    std::fs::write(f.regras_path("old"), roles::write("", &old_role).unwrap()).unwrap();

    let (a, _) = f.save("a");
    let b = oc::resolve(&f.home, &f.pair_dir, "b", "tmux").unwrap();
    assert_ne!(a.gid, b.gid);
    assert!(!b.grouped);
    assert_eq!(orq::read(Path::new(&b.path)).unwrap(), (String::new(), 0.0));
    assert_eq!(roles::read(&std::fs::read_to_string(&a.path).unwrap())[0].conta, "chosen");
    assert_eq!(oc::resolve(&f.home, &f.pair_dir, "a", "tmux").unwrap().path, a.path);

    let (old, _) = f.save("same");
    f.identity("same", "another-life", "initial");
    let new_ctx = oc::resolve(&f.home, &f.pair_dir, "same", "tmux").unwrap();
    assert_ne!(new_ctx.gid, old.gid);
    assert_eq!(orq::read(Path::new(&new_ctx.path)).unwrap(), (String::new(), 0.0));
}

#[test]
fn context_promotion_redirects_conflicts_and_preserves_competing_contract() {
    let f = CtxFixture::new(&["planner", "arbiter"]);
    let (ctx, mtime) = f.save("planner");
    let before = std::fs::read_to_string(&ctx.path).unwrap();
    f.orq_sidecar("arbiter", "real");

    // Stale mtime conflicts.
    assert!(oc::promote(&f.home, &f.pair_dir, "planner", "real", Some(0.0), "tmux").unwrap_err().contains("mudou desde"));
    assert!(Path::new(&ctx.path).is_file() && !f.regras_path("real").exists());

    // Competing contract is never overwritten.
    std::fs::write(f.regras_path("real"), "another contract").unwrap();
    assert!(oc::promote(&f.home, &f.pair_dir, "planner", "real", Some(mtime), "tmux").unwrap_err().contains("outro contrato"));
    assert_eq!(std::fs::read_to_string(f.regras_path("real")).unwrap(), "another contract");
    std::fs::remove_file(f.regras_path("real")).unwrap();

    // Clean promotion preserves record and redirects source.
    oc::promote(&f.home, &f.pair_dir, "planner", "real", Some(mtime), "tmux").unwrap();
    let grouped = oc::resolve(&f.home, &f.pair_dir, "planner", "tmux").unwrap();
    assert!(grouped.grouped && grouped.gid == "real" && grouped.prefix == "planner");
    assert_eq!(std::fs::read_to_string(&grouped.path).unwrap(), before);
    assert!(roles::read(&std::fs::read_to_string(&ctx.path).unwrap()).is_empty());
    assert_eq!(oc::resolve(&f.home, &f.pair_dir, "arbiter", "tmux").unwrap().path, grouped.path);

    // Write started before promotion conflicts.
    assert!(oc::write(&f.home, &f.pair_dir, &ctx, &before, mtime).unwrap_err().contains("mudou desde"));

    // Both planner and arbiter edit the same promoted table.
    let rev = roles::Role {
        papel: "revisor".into(), sessao: "mobile-review*".into(), provider: "claude".into(),
        conta: "selected".into(), ..Default::default()
    };
    let next = roles::write(&before, &rev).unwrap();
    oc::write(&f.home, &f.pair_dir, &grouped, &next, mtime).unwrap();
    let accounts: Vec<String> = roles::read(&std::fs::read_to_string(&grouped.path).unwrap())
        .into_iter()
        .map(|p| p.conta)
        .collect();
    assert_eq!(accounts, ["chosen", "selected"]);
}

#[test]
fn context_archived_and_unknown_group_phases() {
    let f = CtxFixture::new(&["planner", "arbiter", "legacy"]);
    let (ctx, mtime) = f.save("planner");
    let link = f.orq_sidecar("arbiter", "real");
    oc::promote(&f.home, &f.pair_dir, "planner", "real", Some(mtime), "tmux").unwrap();
    std::fs::remove_file(&link).unwrap();

    // Without confirmed archive or ended run -> PromotionConflict.
    let err = oc::resolve(&f.home, &f.pair_dir, "planner", "tmux").unwrap_err();
    assert!(err.contains("confirmar o encerramento"), "{err}");
    assert!(std::fs::read_to_string(&ctx.path).unwrap().contains("hangar-orq-group"));

    // Once archived -> draft resets cleanly.
    std::fs::create_dir_all(f.archive_dir()).unwrap();
    std::fs::rename(f.regras_path("real"), f.archive_dir().join("regras-real-20261019-120000.md")).unwrap();
    let fresh = oc::resolve(&f.home, &f.pair_dir, "planner", "tmux").unwrap();
    assert_eq!(fresh.gid, ctx.gid);
    assert!(!fresh.grouped);
    assert!(roles::read(&std::fs::read_to_string(&fresh.path).unwrap()).is_empty());

    let (body, cur_mt) = orq::read(Path::new(&fresh.path)).unwrap();
    let new_role = roles::Role {
        papel: "executor".into(), sessao: "new-t*".into(), provider: "claude".into(),
        conta: "new-choice".into(), ..Default::default()
    };
    oc::write(&f.home, &f.pair_dir, &fresh, &roles::write(&body, &new_role).unwrap(), cur_mt).unwrap();
    assert_eq!(roles::read(&std::fs::read_to_string(&fresh.path).unwrap())[0].conta, "new-choice");

    // Legacy sidecar link works even without headless identity file.
    f.orq_sidecar("legacy", "real");
    std::fs::remove_file(f.home.join(".hangar/claude-headless/legacy.json")).unwrap();
    let leg = oc::resolve(&f.home, &f.pair_dir, "legacy", "tmux").unwrap();
    assert!(leg.grouped && leg.gid == "real");
}

#[test]
fn context_promote_failure_rollback_and_identity_invariants() {
    let f = CtxFixture::new(&["planner", "same"]);
    let (ctx, _) = f.save("planner");
    let source = Path::new(&ctx.path);
    let dest = f.pair_dir.join("regras-fresh.md");
    let before = std::fs::read_to_string(source).unwrap();
    let (content, version) = orq::read(source).unwrap();

    // Pointer write fails without external edit -> source restored.
    let err = oc::promote_source_with(source, &dest, &content, version, version, |_, _, _| Err("unable".into())).unwrap_err();
    assert!(err.message.contains("origem restaurada"), "{}", err.message);
    assert_eq!(std::fs::read_to_string(source).unwrap(), before);

    // Pointer write fails with external edit -> external edit preserved & destination kept.
    let dest2 = f.pair_dir.join("regras-fresh-2.md");
    let (content2, version2) = orq::read(source).unwrap();
    let err2 = oc::promote_source_with(source, &dest2, &content2, version2, version2, |p, _, _| {
        std::fs::write(p, "external editor").unwrap();
        Err("unable".into())
    })
    .unwrap_err();
    assert!(err2.message.contains("origem não restaurada"), "{}", err2.message);
    assert_eq!(std::fs::read_to_string(source).unwrap(), "external editor");
    assert_eq!(std::fs::read_to_string(&dest2).unwrap(), before);

    // Sidecar identity survives clear and changes when recreated; tmux identity tracks start time.
    f.identity("same", "first", "before");
    let id1 = hangar_orq::identity::identity(&f.home, "same", "tmux").unwrap();
    f.identity("same", "first", "after");
    assert_eq!(hangar_orq::identity::identity(&f.home, "same", "tmux").unwrap(), id1);
    f.identity("same", "second", "after");
    assert_ne!(hangar_orq::identity::identity(&f.home, "same", "tmux").unwrap(), id1);

    let t1 = oc::tmux_identity("42", 1.0, "$1", "100");
    assert_eq!(oc::tmux_identity("42", 1.0, "$1", "100"), t1);
    assert_ne!(oc::tmux_identity("42", 2.0, "$1", "100"), t1);
}

#[test]
fn context_active_gid_ignores_loose_or_unreadable_contracts_and_requires_live_identity() {
    let f = CtxFixture::new(&["arb", "t1", "review1", "t2", "pm1-arb", "pm1-t9", "s1"]);
    // Loose rules files (including invalid UTF-8) never bind a session.
    std::fs::write(f.regras_path("ruim"), b"\xff\xfe| papel | sess\xe3o |\n").unwrap();
    std::fs::write(
        f.regras_path("bom"),
        "## Quem é quem\n\n| papel | sessão | provider | conta | modelo | esforço |\n|---|---|---|---|---|---|\n| árbitro | s1 | claude | padrao | opus | high |\n",
    )
    .unwrap();
    assert_eq!(oc::active_gid(&f.home, "s1", "tmux").unwrap(), None);
    assert_eq!(oc::active_gid(&f.home, "pm1-arb", "tmux").unwrap(), None);

    // Real live run binds arbiter + matched identities, not outsiders.
    let run_dir = runs::root(&f.home).join("current");
    std::fs::create_dir_all(&run_dir).unwrap();
    std::fs::write(
        run_dir.join("orq.json"),
        json!({"auto": true, "arbiter": "arb", "arbiter_identity": "claude:identity:arb"}).to_string(),
    )
    .unwrap();
    let live_events = [
        json!({"tipo": "execucao_inicio", "gid": "real"}),
        json!({"tipo": "task_inicio", "task": 1, "executor": "t1", "par": "review1",
               "session_identities": {"t1": "claude:identity:t1", "review1": "claude:identity:review1"}}),
    ];
    std::fs::write(
        run_dir.join("eventos.jsonl"),
        live_events.iter().map(|e| format!("{e}\n")).collect::<String>(),
    )
    .unwrap();
    assert_eq!(oc::active_gid(&f.home, "arb", "tmux").unwrap().as_deref(), Some("real"));
    assert_eq!(oc::active_gid(&f.home, "t1", "tmux").unwrap().as_deref(), Some("real"));
    assert_eq!(oc::active_gid(&f.home, "review1", "tmux").unwrap().as_deref(), Some("real"));
    assert_eq!(oc::active_gid(&f.home, "t2", "tmux").unwrap(), None);

    // Recreated session identity does not inherit live team.
    f.identity("t1", "new-life:t1", "initial");
    f.identity("arb", "new-life:arb", "initial");
    assert_eq!(oc::active_gid(&f.home, "t1", "tmux").unwrap(), None);
    assert_eq!(oc::active_gid(&f.home, "arb", "tmux").unwrap(), None);

    // Legacy run without session_identities or ended run never binds.
    f.identity("t1", "identity:t1", "initial");
    f.identity("arb", "identity:arb", "initial");
    let ended_events = [
        json!({"tipo": "execucao_inicio", "gid": "old"}),
        json!({"tipo": "task_inicio", "task": 1, "executor": "t1", "par": "review1"}),
        json!({"tipo": "execucao_fim", "resultado": "concluido"}),
    ];
    std::fs::write(
        run_dir.join("eventos.jsonl"),
        ended_events.iter().map(|e| format!("{e}\n")).collect::<String>(),
    )
    .unwrap();
    assert_eq!(oc::active_gid(&f.home, "arb", "tmux").unwrap(), None);
    assert_eq!(oc::active_gid(&f.home, "t1", "tmux").unwrap(), None);
}

// =========================================================================
// test_orq_politica.py
// =========================================================================

const POLICY_DOC: &str = r#"# Contas e modelos desta máquina — política de uso

**Quem decide é o usuário.** Prosa que o app NUNCA toca.

## O que pode

| conta | provider | apelido | modelos | trocar? |
|---|---|---|---|---|
| `200-01` | claude | Rafael e Viana | opus[1m], opus | sim |
| apikey | kimi | Kimi da casa | * | sim |
| opencode-go | pi | Deepseek Claude | deepseek-v4-flash | não |

## O que NÃO pode

- `openrouter` (pi) — não liberada

## Como levantar isto em OUTRA máquina

texto do usuário.
"#;

#[test]
fn policy_read_quota_ids_and_permitted_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let base = home.join(".claude");
    std::fs::create_dir_all(&base).unwrap();
    std::fs::create_dir_all(home.join(".claude-200-01")).unwrap();
    std::fs::create_dir_all(home.join(".claude-claude-200-2")).unwrap();

    let rows = policy::read(POLICY_DOC);
    let keys: Vec<(&str, &str)> = rows.iter().map(|r| (r.conta.as_str(), r.provider.as_str())).collect();
    assert_eq!(keys, [("200-01", "claude"), ("apikey", "kimi"), ("opencode-go", "pi")]);
    assert_eq!(rows[0].modelos, ["opus[1m]", "opus"]);
    assert_eq!(rows[1].modelos, ["*"]);
    assert!(rows[1].trocar);
    assert!(!rows[2].trocar);

    assert_eq!(
        policy::quota_id(&home, &base, "claude", "200-01").unwrap(),
        format!("claude:{}", home.join(".claude-200-01").canonicalize().unwrap().display())
    );
    assert_eq!(
        policy::quota_id(&home, &base, "claude", "claude-200-2").unwrap(),
        format!("claude:{}", home.join(".claude-claude-200-2").canonicalize().unwrap().display())
    );
    assert_eq!(
        policy::quota_id(&home, &base, "claude", "padrao").unwrap(),
        format!("claude:{}", base.canonicalize().unwrap().display())
    );
    assert_eq!(policy::quota_id(&home, &base, "kimi", "apikey").as_deref(), Some("kimi:apikey"));
    assert_eq!(policy::quota_id(&home, &base, "pi", "clinepass"), None);
    assert_eq!(policy::claude_name(&base, &home.join(".claude-claude-200-2")), "claude-200-2");
    assert_eq!(policy::claude_name(&base, &base), "padrao");

    // Empty policy allows accounts but rejects invalid effort.
    assert_eq!(policy::permitted("claude", "qualquer", "sonnet", "high", &[], None), None);
    assert_eq!(policy::permitted("claude", "qualquer", "sonnet", "turbo", &[], None), Some("erro_orq_esforco_invalido"));

    // OMP rows are ignored on read and rejected on update; OMP reuses Pi's row in permitted().
    let omp_doc = POLICY_DOC.replace("| opencode-go | pi |", "| opencode-go | omp |");
    let omp_providers: Vec<String> = policy::read(&omp_doc).into_iter().map(|r| r.provider).collect();
    assert_eq!(omp_providers, ["claude", "kimi"]);
    let bad_omp = policy::Policy { conta: "opencode-go".into(), provider: "omp".into(), apelido: String::new(), modelos: vec!["*".into()], trocar: true };
    assert!(policy::update(POLICY_DOC, Some(&bad_omp), "opencode-go", &[]).unwrap_err().contains("política do omp é a do Pi"));

    let kimi_catalog = json!({"models": [{"alias": "apikey/k3", "efforts": ["low", "high", "max"]}]});
    assert_eq!(policy::permitted("omp", "opencode-go", "deepseek-v4-flash", "max", &rows, Some(&kimi_catalog)), None);
    assert_eq!(policy::permitted("omp", "openrouter", "x/y", "high", &rows, Some(&kimi_catalog)), Some("erro_orq_conta_nao_liberada"));
    assert_eq!(policy::permitted("claude", "200-01", "opus[1m]", "medium", &rows, Some(&kimi_catalog)), None);
    assert_eq!(policy::permitted("claude", "padrao", "opus", "high", &rows, Some(&kimi_catalog)), Some("erro_orq_conta_nao_liberada"));
    assert_eq!(policy::permitted("claude", "200-01", "sonnet", "high", &rows, Some(&kimi_catalog)), Some("erro_orq_modelo_nao_liberado"));
    assert_eq!(policy::permitted("pi", "opencode-go", "glm", "high", &rows, Some(&kimi_catalog)), Some("erro_orq_conta_travada"));
    assert_eq!(policy::permitted("pi", "opencode-go", "deepseek-v4-flash", "max", &rows, Some(&kimi_catalog)), None);
    assert_eq!(policy::permitted("claude", "200-01", "opus", "ultracode", &rows, Some(&kimi_catalog)), Some("erro_orq_esforco_invalido"));
    assert_eq!(policy::permitted("kimi", "apikey", "apikey/k3", "medium", &rows, Some(&kimi_catalog)), Some("erro_orq_esforco_invalido"));
    assert_eq!(policy::permitted("kimi", "apikey", "apikey/k3", "max", &rows, Some(&kimi_catalog)), None);
    assert_eq!(policy::permitted("kimi", "apikey", "apikey/desconhecido", "qualquer", &rows, Some(&kimi_catalog)), None);
}

#[test]
fn policy_inventory_update_disable_and_migration() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let base = home.join(".claude");
    std::fs::create_dir_all(&base).unwrap();
    std::fs::create_dir_all(home.join(".claude-200-01")).unwrap();
    std::fs::create_dir_all(home.join(".claude-claude-200-2")).unwrap();
    std::fs::create_dir_all(home.join(".hangar")).unwrap();

    let facts: policy::InventoryFacts = serde_json::from_value(json!({
        "base": base,
        "aliases": {},
        "claude": [
            {"account": {"path": base, "label": "Felizardo"}},
            {"account": {"path": home.join(".claude-200-01"), "label": "Rafael"}},
            {"account": {"path": home.join(".claude-claude-200-2"), "label": "Ricardo"}}
        ],
        "kimi_names": ["apikey"],
        "kimi": {"default": null, "models": [
            {"alias": "apikey/k3", "provider": "apikey", "id": "k3", "name": "K3",
             "context_length": 1000000, "efforts": ["low", "high", "max"], "default_effort": "high"}
        ]},
        "pi": [
            {"provider": "opencode-go", "id": "deepseek-v4-flash", "context": "128k", "thinking": true},
            {"provider": "openrouter", "id": "x/y", "context": "8k", "thinking": false}
        ],
        "codex": [{"account": {"id": "default", "home": home.join(".codex"), "is_default": true}, "models": [
            {"id": "gpt-6-astra", "name": "GPT-6 Astra", "desc": "", "efforts": ["low", "high"], "default_effort": "high"}
        ]}]
    }))
    .unwrap();
    let inv = policy::inventory_from(facts);
    let keys: Vec<(&str, &str)> = inv
        .iter()
        .map(|i| (i["provider"].as_str().unwrap(), i["conta"].as_str().unwrap()))
        .collect();
    assert_eq!(
        keys,
        [("claude", "padrao"), ("claude", "200-01"), ("claude", "claude-200-2"),
         ("kimi", "apikey"), ("pi", "opencode-go"), ("pi", "openrouter"), ("codex", "openai-codex")]
    );
    assert_eq!(inv[3]["modelos"][0]["id"], "apikey/k3");
    assert_eq!(inv[3]["modelos"][0]["efforts"], json!(["low", "high", "max"]));

    // Update preserves surrounding prose and refreshes "O que NÃO pode".
    let added = policy::Policy {
        conta: "claude-200-2".into(), provider: "claude".into(), apelido: "Ricardo".into(),
        modelos: vec!["opus".into()], trocar: true,
    };
    let updated = policy::update(POLICY_DOC, Some(&added), "claude-200-2", &inv).unwrap();
    assert!(updated.contains("Prosa que o app NUNCA toca.") && updated.contains("texto do usuário."));
    assert!(updated.contains("| claude-200-2 | claude | Ricardo | opus | sim |"));
    let disallowed = updated.split("## O que NÃO pode").nth(1).unwrap().split("## Como").next().unwrap();
    assert!(disallowed.contains("`padrao` (claude)") && disallowed.contains("`openrouter` (pi)"));
    assert!(!disallowed.contains("`claude-200-2`") && !disallowed.contains("`200-01`"));

    // Disable moves account to "O que NÃO pode".
    let disabled = policy::update(POLICY_DOC, None, "apikey", &inv).unwrap();
    let remaining: Vec<String> = policy::read(&disabled).into_iter().map(|c| c.conta).collect();
    assert_eq!(remaining, ["200-01", "opencode-go"]);
    assert!(disabled.contains("`apikey` (kimi) — não liberada"));

    // Absent file gets both sections.
    let fresh = policy::update(
        "",
        Some(&policy::Policy { conta: "padrao".into(), provider: "claude".into(), apelido: "F".into(), modelos: vec!["*".into()], trocar: true }),
        "padrao",
        &inv,
    )
    .unwrap();
    assert!(fresh.starts_with("## O que pode\n\n| conta |") && fresh.contains("## O que NÃO pode"));

    // Migration from ~/.claude/orquestracao-contas.md to ~/.hangar/orquestracao-contas.md.
    let old = base.join("orquestracao-contas.md");
    let dest = policy::path(&home);
    std::fs::write(&old, POLICY_DOC).unwrap();
    assert!(policy::migrate(&home, &base));
    assert!(!old.exists() && std::fs::read_to_string(&dest).unwrap() == POLICY_DOC);
    assert!(!policy::migrate(&home, &base));

    // When both exist, does not merge.
    std::fs::write(&old, "antigo").unwrap();
    assert!(!policy::migrate(&home, &base));
    assert_eq!(std::fs::read_to_string(&old).unwrap(), "antigo");
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), POLICY_DOC);

    // Symlink is never moved.
    #[cfg(unix)]
    {
        std::fs::remove_file(&dest).unwrap();
        std::fs::remove_file(&old).unwrap();
        let outside = home.join("fora.md");
        std::fs::write(&outside, "x").unwrap();
        std::os::unix::fs::symlink(&outside, &old).unwrap();
        assert!(!policy::migrate(&home, &base));
        assert!(old.symlink_metadata().unwrap().file_type().is_symlink());
    }
}
