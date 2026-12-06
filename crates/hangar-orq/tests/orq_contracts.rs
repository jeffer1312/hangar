//! Contratos de `markdown`, `roles`, `runs::group_phase` e `identity` da orquestração.
//! Portados de `backend/tests/{test_orq_md,test_orq_papeis,test_orq_group,test_orq_identity}.py`.

use hangar_orq::{self as orq, identity, markdown as md, roles, runs};
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

const CAB: [&str; 6] = ["papel", "sessão", "provider", "conta", "modelo", "esforço"];

const CONTRATO: &str = r#"> Sessões deste grupo: leiam a página do seu papel.

# Regras do grupo — PM-1

Plano: `docs/x.md`.

## Quem é quem

| Papel | Sessão | Provider | Conta | Modelo | Esforço |
|---|---|---|---|---|---|
| árbitro | `pm1-arbitro` | claude | **claude-200-3** | `opus[1m]` | high |
| executor | `pm1-t*` | claude | 200-01 | opus[1m] | medium |

Aviso de grupo contradizendo esta tabela: vale a tabela.

```
| papel | sessão | provider | conta | modelo | esforço |
|---|---|---|---|---|---|
| exemplo | x | claude | y | z | low |
```

## Gates

- nada aqui muda.
"#;

const REGRAS: &str = r#"# Regras — PM-1

## Quem é quem

| papel | sessão | provider | conta | modelo | esforço |
|---|---|---|---|---|---|
| árbitro | pm1-arbitro | claude | claude-200-3 | opus[1m] | high |
| executor | pm1-t* | Claude | 200-01 | opus[1m] | medium |
| revisão final | pm1-final | claude | claude-200-3 | opus[1m] | - |

## Gates
"#;

fn headers() -> Vec<String> {
    CAB.iter().map(|s| (*s).to_owned()).collect()
}

fn role_json(r: &roles::Role) -> Value {
    serde_json::to_value(r).unwrap()
}

fn make_role(papel: &str, sessao: &str, provider: &str, conta: &str, modelo: &str, esforco: &str) -> roles::Role {
    roles::Role {
        papel: papel.into(),
        sessao: sessao.into(),
        provider: provider.into(),
        conta: conta.into(),
        modelo: modelo.into(),
        esforco: esforco.into(),
        ..Default::default()
    }
}

// =========================================================================
// test_orq_md.py
// =========================================================================

#[test]
fn md_read_and_mtime_come_from_same_file_during_replace() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("record.md");
    let replacement = dir.path().join("new.md");
    std::fs::write(&path, "old").unwrap();
    let (_, old_mtime) = orq::read(&path).unwrap();
    std::fs::write(&replacement, "new").unwrap();
    let newer = UNIX_EPOCH + Duration::from_secs_f64(old_mtime + 10.0);
    std::fs::OpenOptions::new().write(true).open(&replacement).unwrap().set_modified(newer).unwrap();

    let file = std::fs::File::open(&path).unwrap();
    std::fs::rename(&replacement, &path).unwrap();
    let (content, mtime) = orq::read_open(file).unwrap();
    assert_eq!(content, "old");
    assert!((mtime - old_mtime).abs() < 1e-3, "mtime={mtime} old={old_mtime}");
}

#[test]
fn md_reads_table_normalizing_headers_and_decorations() {
    let rows = md::table(CONTRATO, &headers());
    let papeis: Vec<&str> = rows.iter().map(|r| r["papel"].as_str().unwrap()).collect();
    assert_eq!(papeis, ["árbitro", "executor"]);
    assert_eq!(rows[0]["conta"], "claude-200-3");
    assert_eq!(rows[0]["sessão"], "pm1-arbitro");
    assert_eq!(rows[1]["sessão"], "pm1-t*");
}

#[test]
fn md_ignores_table_inside_code_fence() {
    let only_fence = "```\n| papel | sessão | provider | conta | modelo | esforço |\n|---|\n| a | b | c | d | e | f |\n```\n";
    assert!(md::table(only_fence, &headers()).is_empty());
}

#[test]
fn md_replaces_row_in_place_and_preserves_rest() {
    let updated = md::replace_row(
        CONTRATO,
        &headers(),
        &["executor".into()],
        &json!({
            "papel": "executor", "sessão": "pm1-t*", "provider": "claude",
            "conta": "200-01", "modelo": "opus[1m]", "esforço": "high"
        }),
        "Quem é quem",
    )
    .unwrap();
    assert!(updated.contains("| executor | pm1-t* | claude | 200-01 | opus[1m] | high |"));
    assert!(!updated.contains("| executor | `pm1-t*` | claude | 200-01 | opus[1m] | medium |"));
    assert!(updated.contains("## Gates") && updated.contains("vale a tabela") && updated.contains("| exemplo | x |"));
    assert_eq!(md::table(&updated, &headers())[1]["esforço"], "high");
}

#[test]
fn md_appends_new_role_before_following_prose() {
    let updated = md::replace_row(
        CONTRATO,
        &headers(),
        &["revisor".into()],
        &json!({
            "papel": "revisor", "sessão": "pm1-rev", "provider": "kimi",
            "conta": "apikey", "modelo": "apikey/k3", "esforço": "high"
        }),
        "Quem é quem",
    )
    .unwrap();
    let papeis: Vec<String> = md::table(&updated, &headers())
        .into_iter()
        .map(|r| r["papel"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(papeis, ["árbitro", "executor", "revisor"]);
    assert!(updated.find("| revisor |").unwrap() < updated.find("Aviso de grupo").unwrap());
}

#[test]
fn md_creates_missing_table_under_heading() {
    let updated = md::replace_row(
        "# só prosa\n",
        &headers(),
        &["árbitro".into()],
        &json!({
            "papel": "árbitro", "sessão": "a", "provider": "claude",
            "conta": "padrao", "modelo": "opus", "esforço": "high"
        }),
        "Quem é quem",
    )
    .unwrap();
    assert!(updated.starts_with("# só prosa\n\n## Quem é quem\n\n| papel |"));
    assert_eq!(md::table(&updated, &headers())[0]["conta"], "padrao");
}

#[test]
fn md_empty_cell_becomes_dash_and_reads_back_empty() {
    let updated = md::replace_row("", &headers(), &["x".into()], &json!({"papel": "x"}), "T").unwrap();
    assert!(updated.contains("| x | - | - | - | - | - |"));
    assert_eq!(md::table(&updated, &headers())[0]["modelo"], "");
}

#[test]
fn md_rejects_dirty_cells() {
    for dirty in ["a|b", "a\nb", "a\rb"] {
        assert!(md::replace_row("", &headers(), &["x".into()], &json!({"papel": dirty}), "T").is_err(), "{dirty:?}");
    }
}

#[test]
fn md_removes_row() {
    let updated = md::remove_row(CONTRATO, &headers(), &["executor".into()]);
    let papeis: Vec<String> = md::table(&updated, &headers())
        .into_iter()
        .map(|r| r["papel"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(papeis, ["árbitro"]);
    assert_eq!(md::remove_row("nada", &headers(), &["x".into()]), "nada");
}

#[test]
fn md_replaces_section_up_to_next_heading() {
    let updated = md::replace_section(CONTRATO, "Gates", "- só isto");
    assert!(!updated.contains("- nada aqui muda."));
    assert!(updated.trim_end().ends_with("## Gates\n\n- só isto"));
    assert!(updated.contains("## Quem é quem"));
    assert!(md::replace_section("x\n", "Nova", "corpo").ends_with("## Nova\n\ncorpo\n"));
}

// =========================================================================
// test_orq_papeis.py
// =========================================================================

#[test]
fn roles_read_and_write_role() {
    let ps = roles::read(REGRAS);
    let names: Vec<&str> = ps.iter().map(|p| p.papel.as_str()).collect();
    assert_eq!(names, ["árbitro", "executor", "revisão final"]);
    assert_eq!(md::normalize(&ps[0].papel), "arbitro");
    assert_ne!(md::normalize(&ps[1].papel), "arbitro");
    assert_eq!(ps[1].provider, "claude");
    assert_eq!(ps[2].esforco, "");

    let updated_role = make_role("executor", "pm1-t*", "kimi", "apikey", "apikey/k3", "high");
    let updated = roles::write(REGRAS, &updated_role).unwrap();
    assert_eq!(role_json(&roles::read(&updated)[1]), role_json(&updated_role));
    assert!(updated.contains("## Gates"));
    assert!(roles::write(REGRAS, &make_role("x|y", "s", "claude", "c", "m", "e")).is_err());
}

#[test]
fn roles_rotation_keeps_multiple_rows_and_promotes_in_place() {
    let mut r1 = make_role("revisor", "pm1-rev*", "claude", "200-01", "opus", "high");
    r1.vez = "1".into();
    let mut r2 = make_role("revisor", "pm1-rev*", "pi", "codex", "luna", "max");
    r2.vez = "2".into();
    let mut r3 = make_role("revisor", "pm1-rev*", "kimi", "apikey", "k3", "");
    r3.vez = "3".into();

    let t = roles::write(REGRAS, &r1).unwrap();
    let t = roles::write(&t, &r2).unwrap();
    let t = roles::write(&t, &r3).unwrap();

    let all = roles::read(&t);
    let revs: Vec<&roles::Role> = all.iter().filter(|p| p.papel == "revisor").collect();
    assert_eq!(revs.iter().map(|p| p.vez.as_str()).collect::<Vec<_>>(), ["1", "2", "3"]);
    assert_eq!(revs.iter().map(|p| p.conta.as_str()).collect::<Vec<_>>(), ["200-01", "codex", "apikey"]);
    assert_eq!(all.iter().take(3).map(|p| p.papel.as_str()).collect::<Vec<_>>(), ["árbitro", "executor", "revisão final"]);
    assert!(t.contains("## Gates"));
    assert!(roles::headers(&t).is_some_and(|h| h.iter().any(|c| c == "vez")));
    assert_eq!(t.matches("## Quem é quem").count(), 1);
    assert!(t.find("## Quem é quem").unwrap() < t.find("## Gates").unwrap());

    let mut r2_low = r2.clone();
    r2_low.esforco = "low".into();
    let t2 = roles::write(&t, &r2_low).unwrap();
    let revs2: Vec<roles::Role> = roles::read(&t2).into_iter().filter(|p| p.papel == "revisor").collect();
    assert_eq!(revs2.len(), 3);
    assert_eq!(revs2[1].esforco, "low");
}

#[test]
fn roles_without_rotation_never_adds_vez_column() {
    let t = roles::write(REGRAS, &make_role("executor", "pm1-t*", "kimi", "apikey", "apikey/k3", "high")).unwrap();
    assert!(!roles::headers(&t).is_some_and(|h| h.iter().any(|c| c == "vez")));
    assert!(!t.contains("| vez |"));
}

#[test]
fn roles_opening_column_only_when_used_and_roundtrips() {
    let plain = roles::write(REGRAS, &make_role("executor", "pm1-t*", "claude", "200-01", "opus", "high")).unwrap();
    assert!(!plain.contains("abertura"));

    let mut p = make_role("executor", "pm1-t*", "claude", "200-01", "opus", "high");
    p.headless = Some(true);
    p.permissao = "bypassPermissions".into();
    p.jev = true;
    p.subagente = "sonnet".into();

    let t = roles::write(REGRAS, &p).unwrap();
    assert!(t.contains("| papel | sessão | provider | conta | modelo | esforço | abertura |"));
    assert!(t.contains("--headless --permissao bypassPermissions --subagente sonnet --jev"));
    let read1 = roles::read(&t);
    assert_eq!(role_json(&read1[1]), role_json(&p));
    assert_eq!(read1[0].headless, None);

    let mut rev = make_role("revisor", "pm1-rev*", "codex", "openai-codex", "", "");
    rev.vez = "1".into();
    rev.headless = Some(true);
    let t2 = roles::write(&t, &rev).unwrap();
    assert!(t2.contains("| papel | vez | sessão | provider | conta | modelo | esforço | abertura |"));
    let read2 = roles::read(&t2);
    assert_eq!(role_json(&read2[1]), role_json(&p));
    assert_eq!(read2[3].headless, Some(true));
    assert_eq!(t2.matches("## Quem é quem").count(), 1);
    assert!(t2.find("## Quem é quem").unwrap() < t2.find("## Gates").unwrap());
}

#[test]
fn roles_window_column_precedes_opening_and_rejects_out_of_range() {
    assert_eq!(roles::write(REGRAS, &roles::read(REGRAS)[0]).unwrap(), REGRAS);

    let mut exec = make_role("executor", "pm1-t*", "claude", "200-01", "opus", "high");
    exec.headless = Some(true);
    let t = roles::write(REGRAS, &exec).unwrap();

    let mut arb = make_role("árbitro", "pm1-arbitro", "claude", "claude-200-3", "opus[1m]", "high");
    arb.janela = "60".into();
    let t = roles::write(&t, &arb).unwrap();

    assert!(t.contains("| papel | sessão | provider | conta | modelo | esforço | janela | abertura |"));
    assert!(t.contains("| high | 60% | - |"));
    let ps = roles::read(&t);
    assert_eq!(ps[0].janela, "60");
    assert_eq!(ps[1].janela, "");
    assert_eq!(ps[1].headless, Some(true));

    let mut bad = make_role("executor", "pm1-t*", "claude", "200-01", "opus", "high");
    bad.janela = "5".into();
    assert!(roles::write(REGRAS, &bad).is_err());
}

#[test]
fn roles_omp_profile_and_spaced_permission_roundtrip() {
    let mut omp = make_role("executor", "pm1-t*", "omp", "omp-1", "", "");
    omp.perfil = "trabalho".into();
    let t = roles::write(REGRAS, &omp).unwrap();
    assert!(t.contains("| --profile trabalho |"));
    let read_omp = &roles::read(&t)[1];
    assert_eq!(role_json(read_omp), role_json(&omp));
    assert_eq!(read_omp.abertura_extra, "");

    let mut codex = make_role("executor", "pm1-t*", "codex", "openai-codex", "gpt-6-astra", "high");
    codex.headless = Some(true);
    codex.permissao = "Full Access".into();
    let t2 = roles::write(REGRAS, &codex).unwrap();
    assert!(t2.contains("| --headless --permissao 'Full Access' |"));
    let read_codex = &roles::read(&t2)[1];
    assert_eq!(role_json(read_codex), role_json(&codex));
    assert_eq!(read_codex.abertura_extra, "");
    assert_eq!(roles::write(&t2, read_codex).unwrap(), t2);
}

#[test]
fn roles_hand_written_opening_flags_survive_panel_save() {
    let t = REGRAS
        .replace(
            "| papel | sessão | provider | conta | modelo | esforço |",
            "| papel | sessão | provider | conta | modelo | esforço | abertura |",
        )
        .replace("|---|---|---|---|---|---|", "|---|---|---|---|---|---|---|")
        .replace(
            "| pm1-t* | Claude | 200-01 | opus[1m] | medium |",
            "| pm1-t* | Claude | 200-01 | opus[1m] | medium | --read-only --headless |",
        );
    let ex = &roles::read(&t)[1];
    assert_eq!(ex.headless, Some(true));
    assert_eq!(ex.abertura_extra, "--read-only");

    let mut updated = make_role("executor", "pm1-t*", "claude", "200-01", "opus", "high");
    updated.permissao = "plan".into();
    updated.abertura_extra = ex.abertura_extra.clone();
    let saved = roles::write(&t, &updated).unwrap();
    assert!(saved.contains("| --permissao plan --read-only |"));
}

#[test]
fn roles_live_match_exact_and_glob() {
    let sessions = vec![
        json!({"name": "pm1-arbitro", "last_activity": 1}),
        json!({"name": "pm1-t3", "last_activity": 10}),
        json!({"name": "pm1-t9", "last_activity": 50}),
        json!({"name": "pm1-t5", "last_activity": 30}),
        json!({"name": "outra", "last_activity": 99}),
    ];
    assert_eq!(roles::live(&make_role("árbitro", "pm1-arbitro", "", "", "", ""), &sessions).as_deref(), Some("pm1-arbitro"));
    assert_eq!(roles::live(&make_role("executor", "pm1-t*", "", "", "", ""), &sessions).as_deref(), Some("pm1-t9"));
    assert_eq!(roles::live(&make_role("x", "pm1-final", "", "", "", ""), &sessions), None);
    assert_eq!(roles::live(&make_role("x", "", "", "", "", ""), &sessions), None);
}

#[test]
fn roles_session_mode_preserves_omission_and_explicit_terminal() {
    for (mode, flag) in [(None, ""), (Some(false), "--terminal"), (Some(true), "--headless")] {
        let mut role = make_role("executor", "test", "claude", "default", "", "");
        role.headless = mode;
        assert_eq!(roles::opening(&role), flag);
        let record = format!(
            "| papel | sessão | provider | conta | modelo | esforço | abertura |\n|---|---|---|---|---|---|---|\n| executor | test | claude | default | - | - | {flag} |\n"
        );
        assert_eq!(roles::read(&record)[0].headless, mode);
    }
}

// =========================================================================
// test_orq_group.py
// =========================================================================

fn seed_run(root: &Path, gid: &str, ended: bool) {
    let d = root.join(format!("2026-09-28-{gid}"));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("orq.json"), json!({"arbiter": "arb", "repo": root, "auto": true}).to_string()).unwrap();
    let mut evs = vec![json!({
        "tipo": "execucao_inicio", "ts": "2026-09-28T10:00:00-03:00",
        "gid": gid, "plano": "p.md", "branch": "main"
    })];
    if ended {
        evs.push(json!({"tipo": "execucao_fim", "ts": "2026-09-28T11:00:00-03:00", "resultado": "ok"}));
    }
    let body: String = evs.iter().map(|e| format!("{e}\n")).collect();
    std::fs::write(d.join("eventos.jsonl"), body).unwrap();
}

#[test]
fn group_phase_follows_run_and_survives_missing_heartbeat() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join(".hangar/orq");
    std::fs::create_dir_all(&root).unwrap();
    seed_run(&root, "g1", false);
    seed_run(&root, "g2", true);
    assert_eq!(runs::group_phase(home.path(), "g1").as_deref(), Some("live"));
    assert_eq!(runs::group_phase(home.path(), "g2").as_deref(), Some("ended"));
    assert_eq!(runs::group_phase(home.path(), "g3"), None);
}

#[test]
fn group_phase_treats_unreadable_events_as_unknown() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join(".hangar/orq");
    std::fs::create_dir_all(&root).unwrap();
    seed_run(&root, "g1", true);
    let ev = root.join("2026-09-28-g1/eventos.jsonl");
    std::fs::remove_file(&ev).unwrap();
    std::fs::create_dir(&ev).unwrap();
    assert_eq!(runs::group_phase(home.path(), "g1").as_deref(), Some("unknown"));
}

#[cfg(unix)]
#[test]
fn group_phase_treats_unreadable_runs_root_as_unknown() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join(".hangar/orq");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o000)).unwrap();
    let phases: Vec<_> = (0..3).map(|_| runs::group_phase(home.path(), "g")).collect();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(phases, vec![Some("unknown".into()); 3]);
}

// =========================================================================
// test_orq_identity.py
// =========================================================================

#[cfg(unix)]
#[test]
fn identity_headless_sidecar_resolves_without_calling_tmux() {
    use std::os::unix::fs::PermissionsExt;
    for (directory, provider) in [("claude-headless", "claude"), ("codex-sessions", "codex")] {
        let dir = tempfile::tempdir().unwrap();
        let side = dir.path().join(".hangar").join(directory);
        std::fs::create_dir_all(&side).unwrap();
        std::fs::write(side.join("worker.json"), json!({"key": "k-1", "provider": provider}).to_string()).unwrap();

        let marker = dir.path().join("mux-called");
        let spy = dir.path().join("spy-tmux");
        std::fs::write(&spy, format!("#!/bin/sh\ntouch \"{}\"\nexit 1\n", marker.display())).unwrap();
        std::fs::set_permissions(&spy, std::fs::Permissions::from_mode(0o755)).unwrap();

        let got = identity::identity(dir.path(), "worker", spy.to_str().unwrap()).unwrap();
        assert_eq!(got, format!("{provider}:k-1"));
        assert!(!marker.exists(), "tmux não deveria ser chamado para {provider}");
    }
}

#[cfg(unix)]
#[test]
fn identity_tmux_session_resolves_on_isolated_server() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let has_tmux = Command::new("tmux").arg("-V").output().is_ok_and(|o| o.status.success());
    if !has_tmux {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let suffix = dir.path().file_name().unwrap().to_string_lossy();
    let sock = format!("orq-id-{}", suffix.chars().filter(|c| c.is_ascii_alphanumeric()).take(12).collect::<String>());
    let mux = dir.path().join("mux");
    std::fs::write(&mux, format!("#!/bin/sh\nexec tmux -L {sock} -f /dev/null \"$@\"\n")).unwrap();
    std::fs::set_permissions(&mux, std::fs::Permissions::from_mode(0o755)).unwrap();

    let status = Command::new(&mux).args(["new-session", "-d", "-s", "worker", "sleep 60"]).status().unwrap();
    assert!(status.success(), "tmux new-session falhou");
    struct Kill(std::path::PathBuf);
    impl Drop for Kill {
        fn drop(&mut self) {
            let _ = Command::new(&self.0).args(["kill-server"]).output();
        }
    }
    let _guard = Kill(mux.clone());

    let got = identity::identity(dir.path(), "worker", mux.to_str().unwrap()).unwrap();
    let parts: Vec<&str> = got.split(':').collect();
    assert!(got.starts_with("tmux:") && parts.get(3).is_some_and(|s| s.starts_with('$')), "{got}");
    assert!(identity::identity(dir.path(), "absent", mux.to_str().unwrap()).is_err());
}
