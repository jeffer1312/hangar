//! Avisos do vigia: entrada e esperado por caso em `tests/cases.rs`.
use super::*;
use crate::push::send::{Notice, Outgoing};
use crate::push::store;
use serde_json::json;

mod cases;

fn parsed(cases: &[&str]) -> Vec<Value> {
    cases.iter().map(|case| serde_json::from_str(case).unwrap()).collect()
}

#[test]
fn summary_keeps_the_notice_text() {
    assert_eq!(cases::SUMMARY.len(), 10);
    for c in parsed(cases::SUMMARY) {
        assert_eq!(summary(c["text"].as_str()).map(Value::from).unwrap_or(Value::Null), c["out"], "{}", c["text"]);
    }
}

#[test]
fn quiet_hours_cross_midnight_and_need_both_ends() {
    assert_eq!(cases::QUIET.len(), 7);
    for c in parsed(cases::QUIET) {
        let now = store::parse_time(c["now"].as_str().unwrap()).unwrap();
        assert_eq!(Value::Bool(store::in_quiet_hours(&c["prefs"], now).unwrap()), c["out"], "{c}");
    }
}

#[test]
fn reset_delay_reads_the_limit_hour() {
    assert_eq!(cases::RESET.len(), 12);
    for c in parsed(cases::RESET) {
        let now = chrono::NaiveDateTime::parse_from_str(c["now"].as_str().unwrap(), "%Y-%m-%dT%H:%M:%S").unwrap();
        assert_eq!(reset_delay(c["reset"].as_str().unwrap(), now).map(Value::from).unwrap_or(Value::Null), c["out"], "{c}");
    }
}

fn outgoing(case: &str) -> Outgoing {
    match case {
        "awaiting_question" => Outgoing::single("s", Notice::Awaiting(Some("Qual ambiente?".into()))),
        "awaiting_default" => Outgoing::single("s", Notice::Awaiting(None)),
        "awaiting_coalesced" => Outgoing::coalesced(&["a".to_owned(), "b".to_owned()].into()),
        "finished_reply" => Outgoing::single("s", Notice::Finished(Some("Tudo pronto".into()))),
        "finished_plain" => Outgoing::single("s", Notice::Finished(None)),
        "dead" => Outgoing::single("s", Notice::Dead),
        "stalled" => Outgoing::single("s", Notice::Stalled),
        "limited_reset" => Outgoing::single("s", Notice::Limited(Some("3pm".into()))),
        "limited_plain" => Outgoing::single("s", Notice::Limited(None)),
        other => panic!("caso sem aviso: {other}"),
    }
}

#[test]
fn payloads_cover_every_subscription_and_expo() {
    let subs = [json!({"subscription": {"endpoint": "e-pt"}, "label": "Casa", "serverId": "s1", "locale": "pt"}),
        json!({"subscription": {"endpoint": "e-en"}, "label": "Work", "serverId": "s2", "locale": "en"}),
        json!({"subscription": {"endpoint": "e-old"}, "label": "", "serverId": "s3"})];
    assert_eq!(cases::PAYLOADS.len(), 9);
    for c in parsed(cases::PAYLOADS) {
        let out = outgoing(c["case"].as_str().unwrap());
        let web: Vec<Value> = subs.iter().map(|s| json!({"endpoint": s["subscription"]["endpoint"], "payload": out.payload(s).unwrap()})).collect();
        assert_eq!(Value::Array(web), c["web"], "{}", c["case"]);
        let expo = json!([{"session": out.session, "title": {"pt": out.title_suffix("pt"), "en": out.title_suffix("en")},
            "body": {"pt": (out.body)("pt"), "en": (out.body)("en")}, "list": out.url.as_deref() == Some("/")}]);
        assert_eq!(expo, c["expo"], "{}", c["case"]);
    }
}

#[test]
fn background_scan_reads_open_turn_and_last_reply() {
    assert_eq!(cases::SCAN.len(), 10);
    for c in parsed(cases::SCAN) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let lines: Vec<&str> = c["lines"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
        std::fs::write(&path, if lines.is_empty() { String::new() } else { lines.join("\n") + "\n" }).unwrap();
        let s = scan(&path, c["now"].as_f64().unwrap()).unwrap();
        assert_eq!((json!(s.open), s.last_reply.map(Value::from).unwrap_or(Value::Null)), (c["open"].clone(), c["last_reply"].clone()), "{}", c["case"]);
    }
}

fn row(spec: &str) -> (String, Option<String>, bool, Option<Option<String>>, bool) {
    let (name, flags) = spec.split_once(':').unwrap_or((spec, ""));
    let limited = flags.starts_with("limited").then(|| flags.split_once('=').map(|(_, r)| r.to_owned()));
    (name.to_owned(), Some(name.to_owned()), flags == "stalled", limited, flags == "orq")
}

fn notice_as_json(name: &str, notice: &Notice) -> Value {
    match notice {
        Notice::Dead => json!(["notify_dead", name]),
        Notice::Stalled => json!(["notify_stalled", name]),
        Notice::Limited(reset) => json!(["notify_limited", name, reset]),
        other => panic!("aviso fora da varredura: {other:?}"),
    }
}

#[test]
fn awaiting_and_finished_for_native_providers_but_stall_for_every_row() {
    for provider in ["claude", "codex", "kimi", "pi", "omp", "antigravity", "opencode"] { assert!(turn_notices(provider), "{provider}"); }
    assert!(!turn_notices("orq"));
    // A varredura não olha o provedor: Kimi travada ainda sai daqui.
    let mut m = Memory::default();
    let notices = m.sweep(&[("kimi-1".into(), Some("k1".into()), true, None)], true);
    assert!(matches!(notices.as_slice(), [(n, Notice::Stalled)] if n == "kimi-1"));
}

#[test]
fn sweep_notices_dead_stalled_and_limited_once() {
    assert_eq!(cases::SWEEP.len(), 5);
    for c in parsed(cases::SWEEP) {
        let mut m = Memory::default();
        let mut got = Vec::new();
        for step in c["steps"].as_array().unwrap() {
            let rows: Vec<_> = step.as_array().unwrap().iter().map(|s| row(s.as_str().unwrap()))
                .filter(|r| !r.4).map(|(n, k, s, l, _)| (n, k, s, l)).collect();
            let notices = m.sweep(&rows, c["notify_dead"].as_bool().unwrap());
            got.push(Value::Array(notices.iter().map(|(n, x)| notice_as_json(n, x)).collect()));
        }
        assert_eq!(Value::Array(got), c["notices"], "{}", c["case"]);
    }
}

#[test]
fn turn_series_keeps_the_first_start() {
    assert_eq!(cases::SERIES.len(), 4);
    for c in parsed(cases::SERIES) {
        let mut m = Memory::default();
        let mut got = Vec::new();
        for step in c["steps"].as_array().unwrap() {
            let (state, ts) = (step[0].as_str().unwrap(), step[1].as_f64().unwrap());
            match state {
                "working" => m.working("sid", ts),
                "idle" => { m.last_idle.insert("sid".into(), ts); }
                _ => m.forget("sid"),
            }
            got.push(m.started.get("sid").map(|v| json!(v)).unwrap_or(Value::Null));
        }
        let want: Vec<Value> = c["started"].as_array().unwrap().iter().map(|v| v.as_f64().map(|f| json!(f)).unwrap_or(Value::Null)).collect();
        assert_eq!(got, want, "{}", c["case"]);
    }
}

#[test]
fn memory_is_only_written_when_it_changed() {
    let dir = tempfile::tempdir().unwrap();
    let path = Memory::path(dir.path());
    let mut saved = None;
    assert!(save_changed(&path, &mut saved, b"{}".to_vec()).unwrap());
    assert!(!save_changed(&path, &mut saved, b"{}".to_vec()).unwrap(), "memória igual foi regravada");
    // Arquivo apagado com o servidor de pé: a próxima gravação o refaz, mesmo sem mudança.
    std::fs::remove_file(&path).unwrap();
    assert!(save_changed(&path, &mut saved, b"{}".to_vec()).unwrap(), "arquivo sumido não foi recriado");
    assert_eq!(std::fs::read(&path).unwrap(), b"{}");
    assert!(save_changed(&path, &mut saved, b"[]".to_vec()).unwrap());
    assert_eq!(std::fs::read(&path).unwrap(), b"[]");
}

#[test]
fn memory_survives_a_restart_so_nothing_is_lost_or_repeated() {
    let dir = tempfile::tempdir().unwrap();
    let path = Memory::path(dir.path());
    let mut m = Memory::default();
    m.working("sid", 100.0);
    assert!(m.sweep(&[("a".into(), Some("sid".into()), true, None), ("b".into(), None, false, None)], true)
        .contains(&("a".into(), Notice::Stalled)));
    save_changed(&path, &mut None, serde_json::to_vec(&m).unwrap()).unwrap();
    let mut back = Memory::load(&path);
    assert_eq!(back.started.get("sid"), Some(&100.0), "o início da série sobrevive: o 'terminou' sai depois do reinício");
    // Ainda travada depois do reinício: não repete; quem não voltou (restauração em curso, reboot) não
    // vira "caiu" em massa.
    let again = back.sweep(&[("a".into(), Some("sid".into()), true, None)], true);
    assert_eq!(again, vec![]);
    // Vista viva nesta execução e sumida depois: aí sim avisa.
    assert_eq!(back.sweep(&[], true), vec![("a".to_owned(), Notice::Dead)]);
}

#[test]
fn auto_resume_rearms_known_limits_only_on_the_first_sweep() {
    let rows = vec![("a".to_owned(), None, false, Some(Some("3pm".to_owned()))), ("b".to_owned(), None, false, Some(None))];
    assert_eq!(resume_candidates(&rows, &[], true), vec![("a".to_owned(), "3pm".to_owned())]);
    assert!(resume_candidates(&rows, &[], false).is_empty(), "limite já conhecido não rearma depois da subida");
    let fresh = [("a".to_owned(), Notice::Limited(Some("3pm".into())))];
    assert_eq!(resume_candidates(&rows, &fresh, false), vec![("a".to_owned(), "3pm".to_owned())]);
}

#[test]
fn auto_resume_needs_an_undelivered_entry_like_python() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!undelivered(dir.path(), "s"), "sem fila");
    let path = crate::locate::queue_path(dir.path(), "s");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "{\"id\":\"1\",\"delivered\":true}\nlixo\n").unwrap();
    assert!(!undelivered(dir.path(), "s"), "tudo entregue");
    std::fs::write(&path, "{\"id\":\"1\",\"delivered\":true}\n{\"id\":\"2\",\"delivered\":false}\n").unwrap();
    assert!(undelivered(dir.path(), "s"));
}

#[test]
fn seeding_resumes_the_finish_of_a_series_open_before_the_restart() {
    let mut m = Memory::default();
    assert!(!seed_resumes_finish(&m, "sid", "idle"), "sem série aberta");
    m.working("sid", 100.0);
    assert!(seed_resumes_finish(&m, "sid", "idle"));
    assert!(!seed_resumes_finish(&m, "sid", "working"));
}

/// TK-12: painel de teclas aberto no pane também é pergunta de verdade (`is_overlay` do Python).
#[test]
fn open_overlay_counts_as_awaiting() {
    assert!(really_awaiting(false, "idle", true));
    assert!(really_awaiting(true, "idle", false));
    assert!(really_awaiting(false, "awaiting_input", false));
    assert!(!really_awaiting(false, "idle", false), "o aviso de 60 s parado do Claude não é pergunta");
}

/// TK-35: com os fatos desconhecidos a lista pode faltar sessão viva; a varredura segue sem dizer que ela caiu.
#[test]
fn sweep_goes_on_without_declaring_dead_while_list_facts_are_unknown() {
    let rows = vec![serde_json::from_value::<hangar_api::session::SessionRow>(json!({"name": "a", "provider": "claude", "jsonl": "/p/a.jsonl"})).unwrap(),
        serde_json::from_value(json!({"name": "o", "provider": "orq"})).unwrap()];
    let produced = |unknown| crate::list::bridge::Produced { rows: Arc::new(rows.clone()), facts_ok: true,
        facts: Arc::new(crate::list::facts::ListFacts { unknown, ..Default::default() }) };
    let mut memory = Memory::default();
    memory.sweep(&[("a".into(), Some("a".into()), false, None), ("b".into(), Some("b".into()), true, Some(None))], true);
    let got = rows_for_sweep(&produced(true), &memory);
    assert_eq!(got.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["a", "b"], "a que faltou segue como vista");
    assert!(memory.sweep(&got, true).is_empty(), "nem caiu, nem travada ou limite de novo");
    let got = rows_for_sweep(&produced(false), &memory);
    assert_eq!(got.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["a"], "orq fora da varredura");
    assert_eq!(memory.sweep(&got, true), [("b".to_owned(), Notice::Dead)], "com os fatos lidos, a ausência vale");

    memory.sweep(&[("closed-while-unknown".into(), None, false, None)], true);
    super::suppress_dead("closed-while-unknown", None);
    assert!(rows_for_sweep(&produced(true), &memory).iter().any(|r| r.0 == "closed-while-unknown"), "ainda fechando");
    super::finish_suppressed_dead("closed-while-unknown");
    assert!(rows_for_sweep(&produced(true), &memory).iter().all(|r| r.0 != "closed-while-unknown"));
    super::clear_suppressed_dead("closed-while-unknown");
}

#[test]
fn long_question_is_clipped_to_fit_the_push_payload() {
    let body = Notice::Awaiting(Some("x".repeat(5000))).body("pt");
    assert_eq!(body.chars().count(), 160);
    assert!(body.ends_with('…'));
    assert_eq!(Notice::Awaiting(Some("Qual ambiente?".into())).body("pt"), "Qual ambiente?");
}

#[test]
fn store_upserts_by_endpoint_and_validates_quiet_hours() {
    let dir = tempfile::tempdir().unwrap();
    store::add(dir.path(), json!({"endpoint": "e1", "keys": {}}), "Casa", "s1", "pt").unwrap();
    store::add(dir.path(), json!({"endpoint": "e1", "keys": {}}), "Casa2", "s1", "en").unwrap();
    assert_eq!(store::subs(dir.path()).unwrap().len(), 1);
    assert_eq!(store::subs(dir.path()).unwrap()[0]["label"], "Casa2");
    assert_eq!(store::add(dir.path(), json!({}), "x", "s", "pt"), Err("subscription sem endpoint"));
    store::prune(dir.path(), &["e1".to_owned()]).unwrap();
    assert!(store::subs(dir.path()).unwrap().is_empty());
    assert_eq!(store::set_quiet_hours(dir.path(), Some("25:00"), Some("07:00")), Err("horario invalido (use HH:MM)"));
    store::set_quiet_hours(dir.path(), Some("22:00"), Some("07:00")).unwrap();
    store::set_muted(dir.path(), "s", true).unwrap();
    assert_eq!(store::settings(dir.path()).unwrap(), json!({"muted": ["s"], "quiet_hours": {"start": "22:00", "end": "07:00"}}));
    store::set_quiet_hours(dir.path(), None, Some("07:00")).unwrap();
    store::set_muted(dir.path(), "s", false).unwrap();
    assert_eq!(store::settings(dir.path()).unwrap(), json!({"muted": [], "quiet_hours": null}));
}

proptest::proptest! {
    #[test]
    fn summary_and_reset_never_panic(text in ".{0,300}", reset in ".{0,20}") {
        let _ = summary(Some(&text));
        let _ = reset_delay(&reset, chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap());
    }
}
