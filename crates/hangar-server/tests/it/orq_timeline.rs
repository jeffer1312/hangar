//! Contratos da timeline, projeção do painel, consumo, cache e tempos da orquestração.
//! Portado de `backend/tests/test_orq_timeline.py`.

use hangar_server::{
    costs,
    orchestration::{
        self as orq,
        panel::{self, NativeProjection, Projection},
        runs, snapshot, timeline,
    },
};
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, AtomicUsize, Ordering},
};

const PARECER: &str = "/home/jefferson/.hangar/orq/2026-09-29-cad3e6fe/pareceres/task-4-r1-revisor.md";

fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../backend/tests/fixtures/orq")
}

fn copy_dir(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let target = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn real_fixture(tmp: &Path) -> PathBuf {
    let d = tmp.join("2026-09-29-cad3e6fe");
    copy_dir(&fixtures_root().join("2026-09-29-cad3e6fe"), &d);
    let mut cfg: Value = serde_json::from_str(&std::fs::read_to_string(d.join("orq.json")).unwrap()).unwrap();
    cfg["plan"] = json!(d.join("plan.orq.md"));
    std::fs::write(d.join("orq.json"), cfg.to_string()).unwrap();
    d
}

fn synth_fixture(tmp: &Path) -> PathBuf {
    let d = tmp.join("synthetic");
    copy_dir(&fixtures_root().join("synthetic"), &d);
    d
}

struct NoScopes;
impl costs::collect::ScopeSource for NoScopes {
    fn fetch(&self) -> Result<costs::collect::Scopes, costs::collect::CollectError> {
        Err(costs::collect::CollectError::NoScopes)
    }
}

fn empty_collector(root: &Path) -> Arc<costs::collect::Collector> {
    Arc::new(costs::collect::Collector::new(
        root.join("index"),
        costs::pricing::default_dir(),
        root.join("areas.json"),
        Arc::new(NoScopes),
    ))
}

fn build_panel(dir: &Path, home: &Path) -> Value {
    let tmp = tempfile::tempdir().unwrap();
    panel::panel(dir, home, Vec::new(), empty_collector(tmp.path()))
}

fn read_lines(dir: &Path) -> Vec<Value> {
    let tl = runs::timeline_path(dir);
    std::fs::read_to_string(tl)
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn parsed_entries(dir: &Path) -> Vec<Value> {
    read_lines(dir)
        .iter()
        .map(|o| timeline::entry(o, Some(dir)).unwrap())
        .collect()
}

fn cut_events(dir: &Path, n: usize) {
    let p = dir.join("eventos.jsonl");
    let lines: Vec<String> = std::fs::read_to_string(&p).unwrap().lines().take(n).map(str::to_owned).collect();
    std::fs::write(&p, format!("{}\n", lines.join("\n"))).unwrap();
}

fn usage_row(source: &str, model: &str, i: u64, o: u64, cw: u64, cr: u64, ts: &str) -> costs::rows::UsageRow {
    serde_json::from_value(json!({
        "ts": costs::py::LocalTs::from_iso(ts).unwrap().0,
        "source": source, "provider": "", "model": model, "project": "/r",
        "session_id": "s", "input": i, "output": o, "cache_write": cw, "cache_read": cr,
        "subagente": false, "account_id": null, "codex_long_context": false,
        "cache_write_1h": 0, "fast": false, "regravado": 0, "regravado_1h": 0
    }))
    .unwrap()
}

#[test]
fn timeline_real_and_synthetic_entries_and_fallbacks() {
    let tmp = tempfile::tempdir().unwrap();
    let real = real_fixture(tmp.path());
    let synth = synth_fixture(tmp.path());

    let rlines = read_lines(&real);
    assert_eq!(rlines.len(), 13);
    let rentries = parsed_entries(&real);

    // Opened, integrated (with/without merge), alarm, decisions, rejected round.
    assert_eq!(rentries[0]["kind"], "advance");
    assert_eq!(rentries[0]["task"], 1);
    assert_eq!(
        rentries[0]["line"],
        json!({"code": "opened", "sessions": [
            {"name": "w-t1", "provider": "claude", "model": "opus[1m]"},
            {"name": "w-review1", "provider": "claude", "model": "opus[1m]"}
        ]})
    );
    assert_eq!(rentries[2]["line"], json!({"code": "integrated", "merge": true}));
    let mut no_merge = rlines[2].clone();
    no_merge["text"] = json!("T1 fechada → integração verde");
    assert_eq!(timeline::entry(&no_merge, None).unwrap()["line"], json!({"code": "integrated", "merge": false}));

    assert_eq!(rentries[1]["kind"], "woke");
    assert_eq!(rentries[1]["alarm"], true);
    assert_eq!(rentries[1]["sender"], "vigia");
    assert_eq!(rentries[1]["decided_by"]["source"], "alarm");

    assert_eq!(rentries[7]["mark"], "decisao");
    assert_eq!(rentries[7]["task"], 4);
    assert!(rentries[7]["parecer"].is_null());
    assert_eq!(rentries[7]["decided_by"]["rule"], "mark");

    assert_eq!(rentries[9]["parecer"], PARECER);
    assert!(!rentries[9]["body"].as_str().unwrap().contains("Parecer:"));

    assert_eq!(rentries[10]["rejected_round"], 1);
    assert!(rentries[10]["question"].is_null());
    assert_eq!(rentries[10]["parecer"], PARECER);

    // Synthetic entries: Jev, regex, errors, delivered, red_back, red_retry.
    let sentries = parsed_entries(&synth);
    assert_eq!(sentries[0]["kind"], "dropped");
    assert_eq!(sentries[0]["decided_by"]["jev"]["p"], 0.97);
    assert_eq!(sentries[0]["decided_by"]["regex_agreed"], true);
    assert_eq!(sentries[1]["decided_by"]["regex_agreed"], false);
    assert_eq!(sentries[2]["kind"], "would_drop");
    assert_eq!(sentries[2]["decided_by"]["source"], "regex");
    assert_eq!(sentries[3]["decided_by"]["jev"]["choice"], "act");
    assert_eq!(sentries[3]["task"], 5);
    assert_eq!(sentries[4]["decided_by"]["source"], "regex");
    assert!(sentries[4]["decided_by"]["jev"]["error"].as_str().unwrap().starts_with("URLError"));
    assert_eq!(sentries[5]["decided_by"]["jev"]["held"], json!(["problem"]));
    assert_eq!(sentries[6]["kind"], "failed");
    assert_eq!(sentries[7]["origin"], "orchestrator");
    assert_eq!(sentries[8]["decided_by"]["rule"], "orchestrator");
    assert_eq!(sentries[9]["kind"], "notice");
    assert_eq!(sentries[10]["line"], json!({"code": "delivered", "round": 1, "commit": "7858997"}));
    assert_eq!(sentries[11]["line"], json!({"code": "red_back", "executor": "w-t3"}));

    let retry = json!({"ts": "2026-09-29T22:00:00-03:00", "kind": "advance", "task": 3, "text": "T3: integração vermelha, rodando de novo uma vez"});
    assert_eq!(timeline::entry(&retry, None).unwrap()["line"], json!({"code": "red_retry"}));
    assert!(timeline::entry(&json!({"kind": "woke", "text": "  "}), None).is_none());
    assert!(timeline::entry(&json!({"kind": "woke"}), None).is_none());
    assert_eq!(timeline::entry(&json!({"kind": "??", "text": "algo"}), None).unwrap()["kind"], "notice");

    // Bad jev-shadow lines skipped + parse_obj + parse_obj_with failure fallback.
    let shadow = synth.join("jev-shadow.jsonl");
    let orig_shadow = std::fs::read_to_string(&shadow).unwrap();
    std::fs::write(&shadow, format!("não é json\n[1]\n{{\"ts\":\"x\",\"text\":\"a\"}}\n{orig_shadow}")).unwrap();
    assert_eq!(parsed_entries(&synth)[0]["decided_by"]["jev"]["p"], 0.97);

    let sl3 = &read_lines(&synth)[3];
    let evs = timeline::parse_obj(sl3, Some(&synth));
    assert_eq!(evs.len(), 1);
    let ev0 = serde_json::to_value(&evs[0]).unwrap();
    assert_eq!(ev0["kind"], "notice");
    assert_eq!(ev0["orq"]["decided_by"]["jev"]["choice"], "act");
    let plain = timeline::parse_obj(sl3, None);
    let pl0 = serde_json::to_value(&plain[0]).unwrap();
    assert_eq!(pl0["id"], ev0["id"]);
    assert!(pl0["orq"]["decided_by"]["jev"].is_null());

    let fallback = timeline::parse_obj_with(sl3, None, |_, _| Err("division by zero".into()));
    let fb0 = serde_json::to_value(&fallback[0]).unwrap();
    assert_eq!(fb0["kind"], "notice");
    assert!(fb0["orq"].is_null());
    assert!(fb0["id"].as_str().unwrap().starts_with("orq:"));

    // SnapshotCache reuse & cap.
    let cache = snapshot::SnapshotCache::<usize, usize>::new(true);
    let mut hits = 0;
    assert_eq!(cache.get(PathBuf::from("run"), 1, || { hits += 1; 10 }), 10);
    assert_eq!(cache.get(PathBuf::from("run"), 1, || { hits += 1; 99 }), 10);
    assert_eq!(hits, 1);
    for i in 0..20 {
        cache.get(PathBuf::from(format!("r{i}")), 1, || i);
    }
    assert!(cache.len() <= 16);
}

#[test]
fn panel_tasks_team_decisions_automation_integration_and_fault_isolation() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let real = real_fixture(tmp.path());
    let synth = synth_fixture(tmp.path());

    let p = build_panel(&real, &home);
    assert_eq!((p["tasks"]["integrated"].as_u64(), p["tasks"]["total"].as_u64(), p["tasks"]["total_known"].as_bool()), (Some(4), Some(44), Some(true)));
    let rows = p["tasks"]["rows"].as_array().unwrap();
    let state_of = |n: u64| rows.iter().find(|r| r["n"] == n).unwrap();
    for n in 1..=4 {
        assert_eq!(state_of(n)["state"], "integrated");
    }
    assert_eq!(state_of(5)["state"], "in_review");
    assert_eq!(state_of(5)["round"], 1);
    assert_eq!(state_of(6)["state"], "queued");

    // Team, decisions (closed after R2), automation, integration.
    let team = p["team"].as_array().unwrap();
    assert_eq!(team.len(), 11);
    assert_eq!(team[0]["name"], "w-arbiter");
    assert_eq!(team[1]["name"], "hangar-mobile-t5");
    assert_eq!(p["decisions"], json!([]));
    assert_eq!(p["automation"]["mode"], json!({"jev": "on", "regex": "shadow"}));
    assert_eq!(p["automation"]["woke"], json!({"total": 4, "decisions": 3, "alarms": 1, "messages": 0}));
    assert_eq!(p["automation"]["alone"], json!({"total": 9, "opened": 5, "integrated": 4, "dropped": 0}));
    assert_eq!(p["integration"]["branch"], "mobile-deliveries-orq");
    assert_eq!(p["integration"]["outcome"], "green");
    assert_eq!(p["integration"]["delivery_checks"], json!({"ok": 5, "total": 5, "failing": []}));

    // Synthetic automation metrics.
    let sp = build_panel(&synth, &home);
    assert_eq!(sp["automation"]["alone"]["dropped"], 2);
    assert_eq!(sp["automation"]["dropped_by_jev"], 2);
    assert_eq!(sp["automation"]["advanced"]["would_drop"], 1);
    assert_eq!(sp["automation"]["advanced"]["disagree"], 1);
    assert_eq!(sp["automation"]["advanced"]["judged"], 4);
    assert_eq!(sp["automation"]["advanced"]["min_confidence"]["p"], 0.62);

    // Fault isolation via custom Projection.
    struct Fault<'a>(&'a str);
    impl Projection for Fault<'_> {
        fn entry(&self, obj: &Value, dir: &Path) -> Result<Option<Value>, String> { NativeProjection.entry(obj, dir) }
        fn team(&self, cfg: &Value, st: &Value, events: &[Value]) -> Result<Vec<Value>, String> {
            if self.0 == "team" { Err("boom".into()) } else { NativeProjection.team(cfg, st, events) }
        }
        fn decisions(&self, entries: &[(Value, Value)], events: &[Value]) -> Result<Vec<Value>, String> {
            if self.0 == "decisions" { Err("boom".into()) } else { NativeProjection.decisions(entries, events) }
        }
    }
    let (out_d, aux_d) = panel::build_with(&real, &home, &Fault("decisions"));
    let pd = panel::attach_consumption(out_d, aux_d, &real, &home, Vec::new(), empty_collector(tmp.path()));
    assert_eq!(pd["decisions"], json!([]));
    assert_eq!(pd["team"].as_array().unwrap().len(), 11);
    assert!(pd["errors"].as_array().unwrap().iter().any(|e| e["file"] == "decisions"));

    let (out_t, aux_t) = panel::build_with(&real, &home, &Fault("team"));
    let pt = panel::attach_consumption(out_t, aux_t, &real, &home, Vec::new(), empty_collector(tmp.path()));
    assert!(pt["consumption"].is_null());
    assert_eq!(pt["team"], json!([]));

    // Swaps + truncated UTF-8 + missing plan + empty run + cut events (open decisions & rejected state).
    let mut f = std::fs::OpenOptions::new().append(true).open(real.join("eventos.jsonl")).unwrap();
    writeln!(f, "{}", json!({"ts": "2026-09-29T22:25:59-03:00", "tipo": "sessao_trocada", "de": "hangar-mobile-t5", "para": "hangar-mobile-t5b", "papel": "executor", "task": 5, "motivo": "x"})).unwrap();
    writeln!(f, "{}", json!({"ts": "2026-09-29T22:25:59-03:00", "tipo": "sessao_trocada", "de": "w-arbiter", "para": "w-arbiter-2", "papel": "arbitro", "motivo": "y"})).unwrap();
    f.write_all(b"{\"tipo\": \"x\", \"motivo\": \"\xc3").unwrap();
    drop(f);
    let p_sw = build_panel(&real, &home);
    assert_eq!(p_sw["team"][0]["name"], "w-arbiter-2");
    assert!(!p_sw["errors"].as_array().unwrap().iter().any(|e| e["file"] == "eventos.jsonl"));

    let real_cut = real_fixture(&tmp.path().join("cut"));
    cut_events(&real_cut, 20);
    let pc = build_panel(&real_cut, &home);
    assert_eq!(pc["decisions"].as_array().unwrap().len(), 2);
    assert_eq!(pc["tasks"]["rows"].as_array().unwrap().iter().find(|r| r["n"] == 4).unwrap()["state"], "rejected");
    cut_events(&real_cut, 18);
    assert_eq!(build_panel(&real_cut, &home)["tasks"]["rows"].as_array().unwrap().iter().find(|r| r["n"] == 2).unwrap()["state"], "approved");

    std::fs::remove_file(real_cut.join("plan.orq.md")).unwrap();
    let p_no_plan = build_panel(&real_cut, &home);
    assert_eq!(p_no_plan["tasks"]["total_known"], false);
    assert!(p_no_plan["errors"].as_array().unwrap().iter().any(|e| e["file"] == "plan"));

    let empty_dir = tmp.path().join("nova");
    std::fs::create_dir_all(&empty_dir).unwrap();
    std::fs::write(empty_dir.join("orq.json"), r#"{"arbiter":"arb","auto":true,"jev":"on","regex":"shadow"}"#).unwrap();
    assert_eq!(build_panel(&empty_dir, &home)["empty"], true);
}

#[test]
fn consumption_compute_cache_timing_and_history_bounds() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let real = real_fixture(tmp.path());

    // Compute consumption across Codex + Claude rows, preserving read-only directory.
    let (out, aux) = panel::build(&real, &home);
    let names: Vec<String> = out["team"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_owned()).collect();
    let rollout = tmp.path().join("rollout.jsonl");
    std::fs::write(&rollout, "").unwrap();
    let rollout_s = rollout.display().to_string();
    let mut sources = orq::consumption::SourcePaths::default();
    sources.insert("w-arbiter".into(), [(rollout.clone(), "codex".into())].into_iter().collect());
    sources.insert("hangar-mobile-t5".into(), [(PathBuf::from("/p/t5.jsonl"), "claude".into())].into_iter().collect());

    let col = empty_collector(tmp.path());
    let (c, _) = orq::consumption::compute_with(
        &real,
        &names,
        &aux,
        &[],
        &col,
        |_| sources.clone(),
        |_prov, path, _until| {
            let p = path.to_string_lossy();
            if p == rollout_s {
                Some(vec![
                    usage_row("codex", "gpt-6.1-sol", 100, 10, 0, 1000, "2026-09-30T01:00:00+00:00"),
                    usage_row("codex", "gpt-6.1-sol", 999, 0, 0, 0, "2026-09-29T20:00:00+00:00"),
                ])
            } else {
                Some(vec![
                    usage_row("claude", "claude-opus-5", 50, 5, 20, 500, "2026-09-30T01:00:00+00:00"),
                    usage_row("claude", "claude-sonnet-5", 1, 1, 0, 10, "2026-09-30T01:00:00+00:00"),
                ])
            }
        },
    )
    .unwrap();
    assert_eq!(c["since"], "2026-09-29T21:53:31-03:00");
    assert_eq!((c["sessions"]["team"].as_u64(), c["sessions"]["measured"].as_u64()), (Some(11), Some(2)));
    assert_eq!(c["totals"]["new"], 100 + 10 + 50 + 5 + 20 + 1 + 1);
    assert_eq!(c["totals"]["cache_read"], 1510);

    // Missing price marks usd_partial = true.
    let mut s_miss = orq::consumption::SourcePaths::default();
    s_miss.insert("hangar-mobile-t5".into(), [(PathBuf::from("/p/t5.jsonl"), "claude".into())].into_iter().collect());
    let (c_miss, _) = orq::consumption::compute_with(
        &real, &names, &aux, &[], &col, |_| s_miss.clone(),
        |_, _, _| Some(vec![usage_row("claude", "modelo-inventado", 1, 1, 0, 0, "2026-09-30T01:00:00+00:00")]),
    ).unwrap();
    assert_eq!(c_miss["missing_prices"], json!(["modelo-inventado"]));
    assert_eq!(c_miss["totals"]["usd_partial"], true);

    // Cache: TTL, hold/queue, stale-while-revalidate, spawn failure recovery.
    let cache = Arc::new(orq::consumption::cache::Cache::default());
    let now = Arc::new(AtomicU64::new(0f64.to_bits()));
    let ticks = now.clone();
    let clock: orq::consumption::cache::Clock = Arc::new(move || f64::from_bits(ticks.load(Ordering::SeqCst)));
    let queue = Arc::new(Mutex::new(Vec::<orq::consumption::cache::Work>::new()));
    let calls = Arc::new(AtomicUsize::new(0));

    let c1 = calls.clone();
    let q1 = queue.clone();
    let (v0, e0) = cache.request("run".into(), clock.clone(), 60.0, 5.0, move || {
        c1.fetch_add(1, Ordering::SeqCst);
        Ok((json!({"computed_at": "old"}), false))
    }, move |w| { q1.lock().unwrap().push(w); Ok(()) });
    assert!(v0.is_null() && e0.is_none() && cache.running("run"));
    queue.lock().unwrap().remove(0)();
    assert!(!cache.running("run") && calls.load(Ordering::SeqCst) == 1);

    let (v1, _) = cache.request("run".into(), clock.clone(), 60.0, 5.0, || Ok((json!({}), false)), |w| { w(); Ok(()) });
    assert_eq!(v1, json!({"computed_at": "old"}));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    now.store(61f64.to_bits(), Ordering::SeqCst);
    let c2 = calls.clone();
    let q2 = queue.clone();
    let (v_stale, _) = cache.request("run".into(), clock.clone(), 60.0, 5.0, move || {
        c2.fetch_add(1, Ordering::SeqCst);
        Ok((json!({"computed_at": "novo"}), false))
    }, move |w| { q2.lock().unwrap().push(w); Ok(()) });
    assert_eq!(v_stale, json!({"computed_at": "old"}));
    queue.lock().unwrap().remove(0)();
    let (v_fresh, _) = cache.request("run".into(), clock.clone(), 60.0, 5.0, || Ok((json!({}), false)), |w| { w(); Ok(()) });
    assert_eq!(v_fresh, json!({"computed_at": "novo"}));
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // Timing bounds & invalid dates.
    let mut evs = vec![
        json!({"tipo": "execucao_inicio", "ts": "2026-09-30T10:00:00+00:00"}),
        json!({"tipo": "task_inicio", "task": 1, "ts": "2026-09-30T10:05:00+00:00"}),
        json!({"tipo": "entrega", "task": 1, "ts": "2026-09-30T10:10:00+00:00"}),
        json!({"tipo": "task_inicio", "task": 2, "ts": "2026-09-30T10:05:00+00:00"}),
        json!({"tipo": "integrada", "task": 1, "ts": "2026-09-30T10:25:00+00:00"}),
    ];
    let out_t = json!({"tasks": {"rows": [{"n": 1}, {"n": 2}, {"n": 3}]}});
    let t_now = runs::when(&json!("2026-09-30T10:30:00+00:00")).unwrap().timestamp_micros() as f64 / 1e6;
    let first = panel::with_timing(out_t.clone(), &json!({"timing": panel::bounds(&evs)}), t_now);
    assert_eq!(first["timing"]["elapsed_seconds"], 1800);
    assert_eq!(first["tasks"]["rows"][0]["timing"]["elapsed_seconds"], 1200);
    assert_eq!(first["tasks"]["rows"][1]["timing"]["elapsed_seconds"], 1500);
    assert!(first["tasks"]["rows"][2]["timing"]["elapsed_seconds"].is_null());

    evs.push(json!({"tipo": "execucao_fim", "ts": "2026-09-30T10:30:00+00:00"}));
    let ended = panel::with_timing(out_t.clone(), &json!({"timing": panel::bounds(&evs)}), t_now + 10_800.0);
    assert_eq!(ended["timing"]["elapsed_seconds"], 1800);

    for (start, finish) in [(Value::Null, Value::Null), (json!("invalid"), Value::Null), (json!("2026-09-30T11:00:00+00:00"), json!("2026-09-30T10:00:00+00:00"))] {
        let res = panel::with_timing(json!({"tasks": {"rows": []}}), &json!({"timing": {"started_at": start, "finished_at": finish, "tasks": {}}}), t_now);
        assert!(res["timing"]["elapsed_seconds"].is_null());
    }

    // History usage excludes records after `until` and rejects records without timestamp.
    let until = runs::when(&json!("2026-09-30T11:00:00+00:00"));
    for provider in ["claude", "codex"] {
        let p = tmp.path().join(format!("{provider}-transcript.jsonl"));
        let lines = if provider == "claude" {
            vec![
                json!({"type": "assistant", "timestamp": "2026-09-30T10:00:00Z", "message": {"id": "r", "model": "claude-opus-5", "usage": {"input_tokens": 100, "output_tokens": 2}}}),
                json!({"type": "assistant", "timestamp": "2026-09-30T12:00:00Z", "message": {"id": "r", "model": "claude-opus-5", "usage": {"input_tokens": 999, "output_tokens": 2}}}),
            ]
        } else {
            vec![
                json!({"type": "event_msg", "timestamp": "2026-09-30T10:00:00Z", "payload": {"type": "token_count", "info": {"total_token_usage": {"input_tokens": 100, "output_tokens": 2}}}}),
                json!({"type": "event_msg", "timestamp": "2026-09-30T12:00:00Z", "payload": {"type": "token_count", "info": {"total_token_usage": {"input_tokens": 999, "output_tokens": 2}}}}),
            ]
        };
        std::fs::write(&p, lines.iter().map(|v| format!("{v}\n")).collect::<String>()).unwrap();
        let rows = orq::consumption::rows_for(provider, &p, until).unwrap();
        assert_eq!(rows.iter().map(|r| r.input).sum::<i64>(), 100);
        assert_eq!(rows.iter().map(|r| r.output).sum::<i64>(), 2);
    }
    let missing_ts = tmp.path().join("missing-time.jsonl");
    std::fs::write(&missing_ts, format!("{}\n", json!({"type": "event_msg", "payload": {"type": "token_count", "info": {"total_token_usage": {"input_tokens": 900}}}}))).unwrap();
    assert!(orq::consumption::rows_for("codex", &missing_ts, until).is_none());

    // Snapshot metadata survives missing original plan file.
    let meta_dir = tmp.path().join("meta-run");
    std::fs::create_dir_all(&meta_dir).unwrap();
    let plan_file = meta_dir.join("2026-09-30-mobile-deliveries.md");
    let content = "# Entregas do aplicativo móvel\n\n## Tasks\n\n| # | What it is |\n|---|---|\n| 1 | Enviar mensagem |\n";
    std::fs::write(&plan_file, content).unwrap();
    std::fs::write(meta_dir.join("orq.json"), json!({"plan": plan_file, "repo": "/fixture/project"}).to_string()).unwrap();
    std::fs::write(meta_dir.join("plan.snapshot.md"), content).unwrap();
    let m1 = orq::command("run-metadata", &json!({"directory": meta_dir})).unwrap();
    assert_eq!(m1["title"], "Entregas do aplicativo móvel");
    assert_eq!(m1["total_tasks"], 1);
    std::fs::remove_file(&plan_file).unwrap();
    let m2 = orq::command("run-metadata", &json!({"directory": meta_dir})).unwrap();
    assert_eq!(m2["title"], "Entregas do aplicativo móvel");
    assert!(m2["error"].is_null());
    assert_eq!(m2["tasks"], json!([{"n": 1, "title": "Enviar mensagem"}]));
}
