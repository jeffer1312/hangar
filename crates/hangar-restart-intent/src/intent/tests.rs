use super::*;
use hangar_boot::life::Stop;

const NOW: u64 = 1_800_000_000;
/// O `started` de `life` em UTC.
const STARTED: &str = "2026-11-17T13:00:00Z";

fn life(pid: u32, unclean: bool, stop: Option<(&str, bool)>) -> Previous {
    Previous {
        pid: Some(pid),
        started: Some("2026-11-17T10:00:00-03:00".into()),
        unclean,
        stop: stop.map(|(cause, failed)| Stop {
            cause: Some(cause.into()),
            failed,
            at: None,
        }),
    }
}

fn intent(kind: ExitKind, cause: &str, pid: u32, ts: u64) -> Intent {
    Intent {
        kind,
        cause: cause.into(),
        from: Some("0.1.0.9000".into()),
        to: Some("0.1.0.9010".into()),
        pid,
        ts,
    }
}

fn started() -> Option<String> {
    Some(STARTED.into())
}

#[test]
fn exit_update_comes_from_the_intent() {
    let record = classify(
        &life(41, false, Some(("sigterm", false))),
        Some(&intent(ExitKind::Update, "package", 41, NOW - 30)),
        None,
        NOW,
    );
    assert_eq!(
        record,
        ExitRecord {
            kind: ExitKind::Update,
            cause: Some("package".into()),
            from: Some("0.1.0.9000".into()),
            to: Some("0.1.0.9010".into()),
            when: Some("2027-01-15T07:59:30Z".into())
        }
    );
    // Reinício que o systemd teve de matar pelo prazo continua sendo o pedido.
    assert_eq!(
        classify(
            &life(41, true, None),
            Some(&intent(ExitKind::Update, "package", 41, NOW)),
            Some("timeout"),
            NOW
        )
        .kind,
        ExitKind::Update
    );
}

#[test]
fn exit_intent_of_another_pid_is_ignored() {
    let record = classify(
        &life(41, false, Some(("sigterm", false))),
        Some(&intent(ExitKind::Update, "package", 40, NOW)),
        None,
        NOW,
    );
    assert_eq!(
        record,
        ExitRecord {
            kind: ExitKind::Requested,
            cause: Some("sigterm".into()),
            from: None,
            to: None,
            when: started()
        }
    );
}

/// O instante é o da parada gravada; sem ela, o da marca; sem as duas, o começo da vida.
#[test]
fn exit_when_prefers_the_recorded_stop() {
    let mut stopped = life(41, false, Some(("sigterm", false)));
    stopped.stop.as_mut().unwrap().at = Some(NOW - 5);
    assert_eq!(
        classify(
            &stopped,
            Some(&intent(ExitKind::Update, "package", 41, NOW - 30)),
            None,
            NOW
        )
        .when,
        Some("2027-01-15T07:59:55Z".into())
    );
    assert_eq!(
        classify(&stopped, None, None, NOW).when,
        Some("2027-01-15T07:59:55Z".into())
    );
    assert_eq!(
        classify(
            &life(41, true, None),
            Some(&intent(ExitKind::Update, "package", 41, NOW - 30)),
            None,
            NOW
        )
        .when,
        Some("2027-01-15T07:59:30Z".into())
    );
    assert_eq!(
        classify(&life(41, true, None), None, None, NOW).when,
        started(),
        "queda sem parada gravada: o começo da vida"
    );
    assert_eq!(
        classify(
            &Previous {
                started: None,
                ..life(41, true, None)
            },
            None,
            None,
            NOW
        )
        .when,
        None
    );
    assert_eq!(
        utc_secs(1_800_000_000).as_deref(),
        Some("2027-01-15T08:00:00Z")
    );
}

#[test]
fn exit_expired_intent_is_ignored() {
    let old = intent(ExitKind::Requested, "restart_only", 41, NOW - 600);
    assert_eq!(
        classify(&life(41, true, None), Some(&old), None, NOW).kind,
        ExitKind::Crash
    );
    let fresh = intent(ExitKind::Requested, "restart_only", 41, NOW - 599);
    assert_eq!(
        classify(&life(41, true, None), Some(&fresh), None, NOW).kind,
        ExitKind::Requested
    );
}

#[test]
fn exit_requested_stop_keeps_the_signal() {
    let record = classify(
        &life(41, false, Some(("sigint", false))),
        None,
        Some("signal"),
        NOW,
    );
    assert_eq!(
        record,
        ExitRecord {
            kind: ExitKind::Requested,
            cause: Some("sigint".into()),
            from: None,
            to: None,
            when: started()
        }
    );
    // Parada do lançador sem causa conhecida.
    let launcher = Previous {
        stop: Some(Stop {
            cause: None,
            failed: false,
            at: Some(NOW - 1),
        }),
        ..life(41, false, None)
    };
    assert_eq!(
        classify(&launcher, None, None, NOW),
        ExitRecord {
            kind: ExitKind::Requested,
            cause: None,
            from: None,
            to: None,
            when: Some("2027-01-15T07:59:59Z".into())
        }
    );
}

#[test]
fn exit_serve_failed_is_a_crash() {
    let failed = life(41, false, Some(("serve_failed", true)));
    assert_eq!(
        classify(&failed, None, None, NOW),
        ExitRecord {
            kind: ExitKind::Crash,
            cause: Some("serve_failed".into()),
            from: None,
            to: None,
            when: started()
        }
    );
    assert_eq!(
        classify(&failed, None, Some("exit-code"), NOW)
            .cause
            .as_deref(),
        Some("exit_code")
    );
    assert_eq!(
        classify(&failed, None, Some("core-dump"), NOW)
            .cause
            .as_deref(),
        Some("core_dump")
    );
}

#[test]
fn exit_oom_kill_is_out_of_memory() {
    let record = classify(&life(41, true, None), None, Some("oom-kill"), NOW);
    assert_eq!(
        record,
        ExitRecord {
            kind: ExitKind::Crash,
            cause: Some("out_of_memory".into()),
            from: None,
            to: None,
            when: started()
        }
    );
    assert_eq!(
        classify(&life(41, true, None), None, None, NOW).cause,
        None,
        "Windows e macOS: sem causa"
    );
}

#[test]
fn exit_line_has_only_text_fields() {
    let record = ExitRecord {
        kind: ExitKind::Update,
        cause: Some("package".into()),
        from: Some("a".into()),
        to: None,
        when: None,
    };
    assert_eq!(
        record.line(Some(" ")),
        json!({"evento": "hangar_server.saida", "nivel": "aviso", "tipo": "update", "causa": "package", "de": "a"})
    );
    let crash = ExitRecord {
        kind: ExitKind::Crash,
        cause: None,
        from: None,
        to: None,
        when: started(),
    };
    assert_eq!(
        crash.line(Some("10:55:02 panic=true")),
        json!({"evento": "hangar_server.saida", "nivel": "aviso", "tipo": "crash",
        "quando": STARTED, "erro": "10:55:02 panic=true"})
    );
}

struct Fixed(Option<&'static str>);
impl Journal for Fixed {
    fn failed_result(&self, since: Option<&str>) -> Option<String> {
        assert_eq!(
            since,
            Some("2026-11-17T10:00:00-03:00"),
            "o journal é lido desde o começo da vida anterior"
        );
        self.0.map(str::to_owned)
    }
}

/// Subida depois de um reinício pedido: a marca gravada antes do reinício explica a saída e é consumida.
#[test]
fn stop_intent_written_before_the_restart_explains_the_next_boot() {
    let dir = tempfile::tempdir().unwrap();
    let hangar = dir.path();
    hangar_boot::life::begin(hangar, "2026-11-17T10:00:00-03:00", |_, _| false).unwrap();
    let pid = mark_fake_server_running(hangar, "2026-11-17T10:00:00-03:00");
    let marked = before_restart(hangar, ExitKind::Requested, "restart_only", None, None);
    let written: Value =
        serde_json::from_slice(&std::fs::read(hangar.join(FILE)).unwrap()).unwrap();
    assert_eq!(
        (
            written["tipo"].as_str(),
            written["causa"].as_str(),
            written["pid"].as_u64()
        ),
        (
            Some("requested"),
            Some("restart_only"),
            Some(u64::from(pid))
        )
    );
    assert!(written.get("de").is_none());
    marked.settle(&Ok::<(), ()>(()));
    let stopped = NOW;
    hangar_boot::life::end_with(hangar, pid, Some("sigterm"), false, stopped).unwrap();
    let begin =
        hangar_boot::life::begin(hangar, "2026-11-17T10:01:00-03:00", |_, _| false).unwrap();
    let lines = previous_exit(
        hangar,
        begin.previous.as_ref(),
        begin.pid,
        || panic!("erro só na queda"),
        &Fixed(None),
        stopped + 3600,
        no_run,
    );
    assert_eq!(
        lines,
        [
            json!({"evento": "hangar_server.saida", "nivel": "aviso", "tipo": "requested", "causa": "restart_only",
        "quando": "2027-01-15T08:00:00Z"})
        ],
        "o quando é o instante da parada gravada, e a volta uma hora depois não vence a marca"
    );
    assert!(!hangar.join(FILE).exists(), "a subida consome a marca");
}

#[test]
fn stop_intent_is_removed_when_the_restart_fails() {
    let dir = tempfile::tempdir().unwrap();
    let hangar = dir.path();
    mark_fake_server_running(hangar, "agora");
    before_restart(hangar, ExitKind::Update, "package", Some("1"), Some("2"))
        .settle(&Err::<(), _>("recusado"));
    assert!(
        !hangar.join(FILE).exists(),
        "reinício recusado com o servidor ainda de pé"
    );
    // Sem servidor de pé, nada é gravado.
    let empty = tempfile::tempdir().unwrap();
    before_restart(empty.path(), ExitKind::Update, "package", None, None).restart_failed();
    assert!(!empty.path().join(FILE).exists());
}

/// A marca vale contra a hora da parada gravada; sem ela, contra a subida.
#[test]
fn exit_intent_is_checked_against_the_recorded_stop() {
    let mut stopped = life(41, false, Some(("sigterm", false)));
    stopped.stop.as_mut().unwrap().at = Some(NOW - 3600 + 5);
    let marked = intent(ExitKind::Update, "package", 41, NOW - 3600);
    assert_eq!(
        classify(&stopped, Some(&marked), None, NOW).kind,
        ExitKind::Update,
        "voltou uma hora depois"
    );
    stopped.stop.as_mut().unwrap().at = Some(NOW - 3600 + 600);
    assert_eq!(
        classify(&stopped, Some(&marked), None, NOW).kind,
        ExitKind::Requested,
        "parada fora do prazo da marca"
    );
}

/// A unit parou o servidor velho e a nova não subiu: o reinício falha, mas a marca fica e a subida
/// seguinte (a da volta) registra a atualização, não um pedido.
#[test]
fn stop_intent_stays_when_the_restart_fails_after_the_server_left() {
    let dir = tempfile::tempdir().unwrap();
    let hangar = dir.path();
    hangar_boot::life::begin(hangar, "2026-11-17T10:00:00-03:00", |_, _| false).unwrap();
    let pid = mark_fake_server_running(hangar, "2026-11-17T10:00:00-03:00");
    let marked = before_restart(hangar, ExitKind::Update, "package", Some("1"), Some("2"));
    let stopped = NOW;
    hangar_boot::life::end_with(hangar, pid, Some("sigterm"), false, stopped).unwrap();
    marked.settle(&Err::<(), _>("a unit nova não subiu"));
    assert!(hangar.join(FILE).exists());
    let begin =
        hangar_boot::life::begin(hangar, "2026-11-17T10:02:00-03:00", |_, _| false).unwrap();
    let lines = previous_exit(
        hangar,
        begin.previous.as_ref(),
        begin.pid,
        String::new,
        &Fixed(None),
        NOW,
        no_run,
    );
    assert_eq!(
        lines,
        [
            json!({"evento": "hangar_server.saida", "nivel": "aviso", "tipo": "update", "causa": "package", "de": "1", "para": "2",
        "quando": "2027-01-15T08:00:00Z"})
        ]
    );
}

/// Primeira atualização para esta versão: a vida anterior (versão sem a parada gravada) não deixa
/// `previous`, mas a marca dela ainda vira a linha, com a hora da marca. Marca de outro pid sai sem linha.
#[test]
fn stop_intent_explains_a_life_that_left_without_stop_record() {
    let dir = tempfile::tempdir().unwrap();
    let hangar = dir.path();
    let write_intent = |pid: u32| {
        std::fs::write(
            hangar.join(FILE),
            json!({"tipo": "update", "causa": "package",
        "de": "0.1.0.9000", "para": "0.1.0.9010", "pid": pid, "ts": NOW - 10})
            .to_string(),
        )
        .unwrap()
    };
    write_intent(41);
    let lines = previous_exit(
        hangar,
        None,
        Some(41),
        || panic!("erro só na queda"),
        &Fixed(None),
        NOW,
        no_run,
    );
    assert_eq!(
        lines,
        [
            json!({"evento": "hangar_server.saida", "nivel": "aviso", "tipo": "update", "causa": "package",
        "de": "0.1.0.9000", "para": "0.1.0.9010", "quando": "2027-01-15T07:59:50Z"})
        ]
    );
    assert!(!hangar.join(FILE).exists(), "a subida consome a marca");
    write_intent(40);
    assert!(
        previous_exit(
            hangar,
            None,
            Some(41),
            String::new,
            &Fixed(None),
            NOW,
            no_run
        )
        .is_empty()
    );
    write_intent(41);
    assert!(
        previous_exit(
            hangar,
            None,
            Some(41),
            String::new,
            &Fixed(None),
            NOW + 600,
            no_run
        )
        .is_empty(),
        "marca vencida"
    );
    assert!(!hangar.join(FILE).exists());
}

/// Queda sem marca: a causa vem do journal e o erro, das últimas linhas do log.
#[test]
fn stop_intent_absent_crash_reads_the_journal_and_the_log() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE), "{torto").unwrap();
    let previous = life(41, true, None);
    let lines = previous_exit(
        dir.path(),
        Some(&previous),
        previous.pid,
        || "10:55:02 panic=true".into(),
        &Fixed(Some("oom-kill")),
        NOW,
        no_run,
    );
    assert_eq!(lines[0]["codigo"], "stop_intent_unreadable");
    assert_eq!(
        lines[1],
        json!({"evento": "hangar_server.saida", "nivel": "aviso", "tipo": "crash", "causa": "out_of_memory",
        "quando": STARTED, "erro": "10:55:02 panic=true"})
    );
    assert!(!dir.path().join(FILE).exists(), "marca ilegível também sai");
}

fn no_run() -> Result<Option<UpdateRun>, &'static str> {
    Ok(None)
}

/// O passo de reiniciar começou 20 s antes da subida.
fn run() -> UpdateRun {
    UpdateRun {
        from: Some("0.1.0.9000".into()),
        to: "0.1.0.9010".into(),
        at: NOW - 20,
    }
}

/// Primeira atualização de uma versão sem a marca: no Windows o executor antigo encerra o servidor à
/// força (saída não limpa, sem parada gravada). O estado dele, no meio do reinício para esta versão,
/// explica a saída como atualização, com a hora do passo, nunca queda. Uma vez só: a versão nova
/// caindo logo depois é queda.
#[test]
fn update_run_explains_an_unclean_exit_without_intent_once() {
    let dir = tempfile::tempdir().unwrap();
    let previous = life(41, true, None);
    let lines = previous_exit(
        dir.path(),
        Some(&previous),
        previous.pid,
        || panic!("erro só na queda"),
        &Fixed(None),
        NOW,
        || Ok(Some(run())),
    );
    assert_eq!(
        lines,
        [
            json!({"evento": "hangar_server.saida", "nivel": "aviso", "tipo": "update", "causa": "package",
        "de": "0.1.0.9000", "para": "0.1.0.9010", "quando": "2027-01-15T07:59:40Z"})
        ]
    );
    let lines = previous_exit(
        dir.path(),
        Some(&previous),
        previous.pid,
        String::new,
        &Fixed(None),
        NOW + 5,
        || Ok(Some(run())),
    );
    assert_eq!(
        lines[0]["tipo"], "crash",
        "o mesmo passo não explica outra saída"
    );
}

/// A vida que subiu depois do passo começar é a versão nova: ela caindo é queda.
#[test]
fn update_run_never_explains_a_life_newer_than_the_step() {
    let dir = tempfile::tempdir().unwrap();
    let previous = life(41, true, None);
    // O passo começou um minuto antes de a vida anterior subir.
    let step = DateTime::parse_from_rfc3339(STARTED).unwrap().timestamp() as u64 - 60;
    let lines = previous_exit(
        dir.path(),
        Some(&previous),
        previous.pid,
        String::new,
        &Fixed(None),
        NOW,
        || Ok(Some(UpdateRun { at: step, ..run() })),
    );
    assert_eq!(lines[0]["tipo"], "crash");
}

/// Estado ilegível vai ao diário com o código, e só quando a marca não explica a saída.
#[test]
fn update_state_unreadable_is_written_only_when_needed() {
    let dir = tempfile::tempdir().unwrap();
    let previous = life(41, true, None);
    let lines = previous_exit(
        dir.path(),
        Some(&previous),
        previous.pid,
        String::new,
        &Fixed(None),
        NOW,
        || Err("update_state_invalid"),
    );
    assert_eq!(
        lines[0],
        json!({"evento": "hangar_server.update_state_unreadable", "nivel": "aviso", "codigo": "update_state_invalid"})
    );
    assert_eq!(lines[1]["tipo"], "crash");
    std::fs::write(
        dir.path().join(FILE),
        json!({"tipo": "requested", "causa": "restart_only", "pid": 41, "ts": NOW - 10})
            .to_string(),
    )
    .unwrap();
    let lines = previous_exit(
        dir.path(),
        Some(&previous),
        previous.pid,
        String::new,
        &Fixed(None),
        NOW,
        || panic!("marca válida não lê o estado"),
    );
    assert_eq!(lines.len(), 1);
}

/// No Linux a versão antiga para limpa e sem `previous`: o estado do executor também vira a linha. Uma
/// marca que não vale para esta vida (de outra vida, deixada por uma volta de versão) não o esconde.
#[test]
fn update_run_explains_a_life_without_stop_record_even_with_a_stale_intent() {
    let dir = tempfile::tempdir().unwrap();
    let hangar = dir.path();
    std::fs::write(
        hangar.join(FILE),
        json!({"tipo": "update", "causa": "package", "pid": 40, "ts": NOW - 10}).to_string(),
    )
    .unwrap();
    let lines = previous_exit(
        hangar,
        None,
        Some(41),
        || panic!("erro só na queda"),
        &Fixed(None),
        NOW,
        || Ok(Some(run())),
    );
    assert_eq!(
        lines,
        [
            json!({"evento": "hangar_server.saida", "nivel": "aviso", "tipo": "update", "causa": "package",
        "de": "0.1.0.9000", "para": "0.1.0.9010", "quando": "2027-01-15T07:59:40Z"})
        ]
    );
    // A marca válida continua vencendo o estado.
    std::fs::write(
        hangar.join(FILE),
        json!({"tipo": "requested", "causa": "restart_only", "pid": 41, "ts": NOW - 10})
            .to_string(),
    )
    .unwrap();
    let lines = previous_exit(
        hangar,
        None,
        Some(41),
        String::new,
        &Fixed(None),
        NOW,
        || Ok(Some(run())),
    );
    assert_eq!(lines[0]["tipo"], "requested");
}

/// Só o executor no passo de reiniciar, indo para a versão que sobe, conta.
#[test]
fn update_run_needs_the_restart_step_toward_this_version() {
    let dir = tempfile::tempdir().unwrap();
    let state =
        |value: Value| std::fs::write(dir.path().join("estado.json"), value.to_string()).unwrap();
    // O executor grava o começo da etapa na hora local, com o fuso.
    let started = "2027-01-15T05:00:00-03:00";
    let at = DateTime::parse_from_rfc3339(started).unwrap().timestamp() as u64;
    state(
        json!({"fase": "rodando", "etapa": "reiniciar", "etapa_inicio": started, "versao_de": "0.1.0.9000", "versao_para": "0.1.0.9010"}),
    );
    assert_eq!(
        update_run(dir.path(), "0.1.0.9010", at + 20),
        Ok(Some(UpdateRun { at, ..run() }))
    );
    assert_eq!(
        update_run(dir.path(), "0.1.0.9011", at + 20),
        Ok(None),
        "outra versão subiu"
    );
    // Executor que morreu deixou o estado assim: uma queda bem depois não vira atualização.
    assert_eq!(
        update_run(dir.path(), "0.1.0.9010", at + 600),
        Ok(None),
        "etapa velha"
    );
    state(json!({"fase": "rodando", "etapa": "reiniciar", "versao_para": "0.1.0.9010"}));
    assert_eq!(
        update_run(dir.path(), "0.1.0.9010", at + 20),
        Ok(None),
        "sem o começo da etapa"
    );
    state(
        json!({"fase": "pronto", "etapa": "reiniciar", "etapa_inicio": started, "versao_para": "0.1.0.9010"}),
    );
    assert_eq!(
        update_run(dir.path(), "0.1.0.9010", at + 20),
        Ok(None),
        "atualização já encerrada"
    );
    state(
        json!({"fase": "rodando", "etapa": "baixar", "etapa_inicio": started, "versao_para": "0.1.0.9010"}),
    );
    assert_eq!(
        update_run(dir.path(), "0.1.0.9010", at + 20),
        Ok(None),
        "ainda baixando"
    );
    std::fs::write(dir.path().join("estado.json"), "{torto").unwrap();
    assert_eq!(
        update_run(dir.path(), "0.1.0.9010", at + 20),
        Err("update_state_invalid"),
        "ilegível vai ao diário"
    );
    std::fs::remove_file(dir.path().join("estado.json")).unwrap();
    assert_eq!(update_run(dir.path(), "0.1.0.9010", at + 20), Ok(None));
}

/// Pid 41 só conta como de pé pelo `same_process` de `before_restart`.
fn mark_fake_server_running(hangar_dir: &Path, now: &str) -> u32 {
    hangar_boot::life::mark_running(hangar_dir, 41, Some(41.0), None, now, |_, _| false).unwrap();
    41
}

fn before_restart(
    hangar_dir: &Path,
    kind: ExitKind,
    cause: &'static str,
    from: Option<&str>,
    to: Option<&str>,
) -> Marked {
    RestartIntent::new(kind, cause).between(from, to).mark(
        hangar_dir,
        || NOW,
        |pid, birth| pid == 41 && birth == 41.0,
    )
}
