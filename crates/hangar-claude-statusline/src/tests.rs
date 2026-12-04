//! Os casos do antigo `scripts/test-statusline.sh`, com entrada, ambiente e relógio falsos, e a régua
//! de largura escrita à mão (independente da que decide a quebra).
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Value, json};

use crate::context::{Context, Zone};
use crate::{git, js, mux, render, usage};

const ENGINE: &str = "motor-teste";
const SESSION_KEY: &str = "0123456789abcdef0123456789abcdef";

/// Domingo, 26/07/2026, 15:02 UTC.
fn now_ms() -> i64 {
    chrono::DateTime::parse_from_rfc3339("2026-07-26T15:02:00Z").expect("data fixa").timestamp_millis()
}

struct World {
    root: tempfile::TempDir,
    spawned: Rc<RefCell<Vec<Vec<String>>>>,
}

impl World {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("pasta temporária");
        for dir in ["home", "tmp", "cwd"] {
            std::fs::create_dir_all(root.path().join(dir)).expect("pasta do teste");
        }
        Self { root, spawned: Rc::default() }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.path().join(rel)
    }

    fn ctx(&self, vars: &[(&str, &str)]) -> Context {
        self.ctx_at(now_ms(), vars)
    }

    fn ctx_at(&self, now_ms: i64, vars: &[(&str, &str)]) -> Context {
        let spawned = Rc::clone(&self.spawned);
        Context {
            home: Some(self.path("home")),
            cwd: Some(self.path("cwd")),
            tmp: self.path("tmp"),
            vars: vars.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect(),
            now_ms,
            live: false,
            zone: Zone::Fixed(0),
            spawn: Box::new(move |args| {
                spawned.borrow_mut().push(args.iter().map(|arg| (*arg).to_owned()).collect());
                Ok(())
            }),
        }
    }

    fn engine_ctx(&self) -> Context {
        self.ctx(&[("CP_ENGINE", ENGINE), ("CP_STATUSLINE_NO_REFRESH", "1")])
    }

    fn usage_cache(&self) -> PathBuf {
        self.path("tmp").join(format!("hangar-engine-usage-{ENGINE}.json"))
    }

    fn spawned(&self) -> Vec<Vec<String>> {
        self.spawned.borrow().clone()
    }
}

fn payload(dir: &Path, duration_ms: u64) -> String {
    json!({
        "session_id": "t1",
        "model": {"display_name": "k3"},
        "workspace": {"current_dir": dir},
        "cost": {"total_cost_usd": 1.04, "total_duration_ms": duration_ms},
        "context_window": {"remaining_percentage": 50, "total_input_tokens": 94000, "total_output_tokens": 5, "context_window_size": 262144},
        "effort": {"level": "high"},
        "thinking": {"enabled": true}
    })
    .to_string()
}

fn transcript_payload(dir: &Path, transcript: &Path) -> String {
    json!({
        "session_id": "t2",
        "model": {"display_name": "k3"},
        "workspace": {"current_dir": dir},
        "transcript_path": transcript,
        "context_window": {"remaining_percentage": 50, "total_input_tokens": 94000, "total_output_tokens": 5, "context_window_size": 262144}
    })
    .to_string()
}

fn draw(ctx: &Context, input: &str) -> String {
    render::render(ctx, input).expect("a barra sai")
}

fn now_s() -> i64 {
    now_ms() / 1000
}

#[test]
fn normal_session_draws_the_same_line_as_the_old_script() {
    let world = World::new();
    let out = draw(&world.ctx(&[]), &payload(&world.path("cwd"), 60_000));
    assert_eq!(
        out,
        "\x1b[1;35m🤖 k3 (high✦)\x1b[0m │ \x1b[97m📁 cwd\x1b[0m │ \x1b[97m💬 94k/5\x1b[0m\x1b[36m 131k/262k\x1b[0m │ \x1b[32m💵 $1.04\x1b[0m │ \x1b[1;97m🕐 15:02 ⏱ 1m\x1b[0m"
    );
}

#[test]
fn context_comes_from_the_current_usage_not_from_the_percentage_of_the_compaction_window() {
    let world = World::new();
    let input = json!({
        "session_id": "t3",
        "model": {"display_name": "k3"},
        "workspace": {"current_dir": world.path("cwd")},
        "context_window": {
            "total_input_tokens": 311_715, "total_output_tokens": 26, "context_window_size": 1_000_000,
            "current_usage": {"input_tokens": 2, "cache_creation_input_tokens": 7470, "cache_read_input_tokens": 304_243, "output_tokens": 26},
            "used_percentage": 78, "remaining_percentage": 22
        }
    })
    .to_string();
    let out = draw(&world.ctx(&[]), &input);
    assert!(out.contains(" 312k/1M"), "{out}");
}

#[test]
fn context_falls_back_to_the_percentage_when_the_current_usage_has_no_tokens() {
    let world = World::new();
    for current in [Value::Null, json!({})] {
        let input = json!({
            "session_id": "t4",
            "model": {"display_name": "k3"},
            "workspace": {"current_dir": world.path("cwd")},
            "context_window": {"total_input_tokens": 0, "total_output_tokens": 0, "context_window_size": 262_144,
                "current_usage": current, "remaining_percentage": 50}
        })
        .to_string();
        let out = draw(&world.ctx(&[]), &input);
        assert!(out.contains(" 131k/262k"), "{current}: {out}");
    }
}

#[test]
fn engine_session_hides_the_anthropic_cost_and_keeps_context_and_effort() {
    let world = World::new();
    let out = draw(&world.engine_ctx(), &payload(&world.path("cwd"), 60_000));
    assert!(!out.contains("$1.04"), "{out}");
    assert!(out.contains("262k"), "{out}");
    // No Kimi o thinking é real: suprimir o esforço seria mentira nova.
    assert!(out.contains("high"), "{out}");
    assert!(!out.contains("⚡5h") && !out.contains("📅7d"), "sem cota guardada não inventa chip: {out}");
    assert!(world.spawned().is_empty(), "CP_STATUSLINE_NO_REFRESH corta a renovação");
    assert!(!world.usage_cache().exists(), "o render nunca grava o cache de cota");
}

#[test]
fn stale_engine_cache_starts_one_detached_refresh() {
    let world = World::new();
    let ctx = world.ctx(&[("CP_ENGINE", ENGINE)]);
    draw(&ctx, &payload(&world.path("cwd"), 60_000));
    draw(&ctx, &payload(&world.path("cwd"), 60_000));
    assert_eq!(world.spawned(), vec![vec!["--refresh-usage".to_owned(), ENGINE.to_owned()]]);
}

#[test]
fn cached_quota_maps_short_window_to_5h_and_long_to_7d() {
    let world = World::new();
    let now = now_s();
    std::fs::write(
        world.usage_cache(),
        json!({"ts": now, "janelas": [{"pct": 36, "reset": now + 3600}, {"pct": 20, "reset": now + 6 * 86_400}]}).to_string(),
    )
    .expect("cache");
    let out = draw(&world.engine_ctx(), &payload(&world.path("cwd"), 60_000));
    assert!(out.contains("⚡5h:36% ↺1h\x1b[0m"), "{out}");
    assert!(out.contains("📅7d:20% ↺sab 15h·6d0h\x1b[0m"), "{out}");
}

#[test]
fn malformed_cache_drops_the_chip_never_the_line() {
    let world = World::new();
    let now = now_s();
    std::fs::write(world.usage_cache(), json!({"ts": now, "janelas": {"nao": "array"}}).to_string()).expect("cache");
    let out = draw(&world.engine_ctx(), &payload(&world.path("cwd"), 60_000));
    assert!(out.contains("262k"), "{out}");
    assert!(!out.contains("⚡5h"), "{out}");

    std::fs::write(world.usage_cache(), json!({"ts": now, "janelas": [null, {"pct": "x"}, {"pct": 42}]}).to_string()).expect("cache");
    let out = draw(&world.engine_ctx(), &payload(&world.path("cwd"), 60_000));
    assert!(!out.contains("⚡5h:NaN"), "{out}");
    assert!(out.contains("⚡5h:42%"), "{out}");
    assert!(!out.contains("⚡5h:42%⚠"), "cache são não marca velho: {out}");
}

#[test]
fn failed_quota_read_marks_the_chip() {
    let world = World::new();
    let now = now_s();
    std::fs::write(
        world.usage_cache(),
        json!({"ts": now, "janelas": [{"pct": 42, "reset": now + 3600}], "erro": "provedor fora do ar"}).to_string(),
    )
    .expect("cache");
    let out = draw(&world.engine_ctx(), &payload(&world.path("cwd"), 60_000));
    // Colado no %: sozinho o ⚠ casaria com o contexto kubectl de produção.
    assert!(out.contains("⚡5h:42%⚠"), "{out}");
}

#[test]
fn normal_session_ignores_the_engine_cache() {
    let world = World::new();
    let now = now_s();
    std::fs::write(world.usage_cache(), json!({"ts": now, "janelas": [{"pct": 42}]}).to_string()).expect("cache");
    let out = draw(&world.ctx(&[]), &payload(&world.path("cwd"), 60_000));
    assert!(!out.contains("⚡5h"), "{out}");
}

fn turn(at: &str, id: &str, input: u64, read: u64) -> String {
    json!({"timestamp": at, "message": {"id": id, "usage": {"input_tokens": input, "cache_read_input_tokens": read, "output_tokens": 10}}}).to_string()
}

fn chip_for(world: &World, lines: &[String]) -> String {
    let transcript = world.path("transcript.jsonl");
    std::fs::write(&transcript, lines.join("\n") + "\n").expect("transcript");
    draw(&world.engine_ctx(), &transcript_payload(&world.path("cwd"), &transcript))
}

#[test]
fn cache_chip_shows_hit_rate_and_the_gap_before_the_last_turn() {
    let world = World::new();
    let out = chip_for(&world, &[
        turn("2026-07-26T10:00:00Z", "m1", 900, 120_000),
        turn("2026-07-26T10:12:00Z", "m2", 1000, 130_000),
        turn("2026-07-26T10:12:00Z", "m2", 1000, 130_000),
    ]);
    assert!(out.contains("♻99%"), "{out}");
    assert!(out.contains("⏳12m"), "{out}");
}

#[test]
fn synthetic_turn_does_not_shorten_the_gap() {
    let world = World::new();
    let synthetic = json!({"timestamp": "2026-07-26T09:40:00Z", "message": {"id": "ms", "model": "<synthetic>",
        "usage": {"input_tokens": 0, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0, "output_tokens": 0}}})
    .to_string();
    let out = chip_for(&world, &[
        turn("2026-07-26T09:00:00Z", "m1", 900, 50_000),
        synthetic,
        turn("2026-07-26T09:52:00Z", "m2", 1000, 190_000),
    ]);
    assert!(out.contains("⏳52m"), "{out}");
    assert!(!out.contains("⏳12m"), "{out}");
}

#[test]
fn gap_in_hours_keeps_the_minutes_unit() {
    let world = World::new();
    let out = chip_for(&world, &[turn("2026-07-26T10:00:00Z", "m1", 900, 120_000), turn("2026-07-26T11:05:00Z", "m2", 1000, 130_000)]);
    assert!(out.contains("⏳1h5m"), "{out}");
}

#[test]
fn reprefill_shows_zero_and_no_gap_for_back_to_back_turns() {
    let world = World::new();
    let out = chip_for(&world, &[turn("2026-07-26T10:00:00Z", "m1", 900, 120_000), turn("2026-07-26T10:01:00Z", "m2", 131_000, 0)]);
    assert!(out.contains("♻0%"), "{out}");
    assert!(!out.contains('⏳'), "{out}");
}

#[test]
fn cache_chip_only_in_engine_and_missing_transcript_breaks_nothing() {
    let world = World::new();
    let transcript = world.path("transcript.jsonl");
    std::fs::write(&transcript, turn("2026-07-26T10:00:00Z", "m1", 900, 120_000)).expect("transcript");
    let out = draw(&world.ctx(&[]), &transcript_payload(&world.path("cwd"), &transcript));
    assert!(!out.contains('♻'), "{out}");
    std::fs::remove_file(&transcript).expect("apagar");
    let out = draw(&world.engine_ctx(), &transcript_payload(&world.path("cwd"), &transcript));
    assert!(out.contains("262k"), "{out}");
    assert!(!out.contains('♻'), "{out}");
}

#[test]
fn cost_sidecar_only_outside_engines() {
    let world = World::new();
    let sidecar = world.path("tmp").join("harness-cost-t1.json");
    draw(&world.engine_ctx(), &payload(&world.path("cwd"), 60_000));
    assert!(!sidecar.exists(), "custo da tabela Anthropic não vai ao cost-tracker em motor");
    draw(&world.ctx(&[]), &payload(&world.path("cwd"), 60_000));
    let written: Value = serde_json::from_slice(&std::fs::read(&sidecar).expect("sidecar de custo")).expect("json");
    assert_eq!(written["cost_usd"].as_f64(), Some(1.04));
    assert_eq!(written["ts"].as_i64(), Some(now_s()));
}

#[test]
fn status_sidecar_has_the_whole_line_without_ansi() {
    let world = World::new();
    let input = json!({"session_id": "t3", "model": {"id": "claude-opus-5-5", "display_name": "Opus 5.5 (1M context)"},
        "workspace": {"current_dir": world.path("cwd")}, "effort": {"level": "xhigh"}})
    .to_string();
    let out = draw(&world.ctx(&[("COLUMNS", "10")]), &input);
    assert!(out.contains('\n'), "a saída do terminal quebra: {out}");
    let sidecar: Value =
        serde_json::from_slice(&std::fs::read(world.path("home/.claude/.hangar-status/t3.json")).expect("sidecar")).expect("json");
    assert_eq!(sidecar["line"], "🤖 Opus5.5·1M (xhigh) │ 📁 cwd │ 🕐 15:02");
    assert_eq!(sidecar["model"], "claude-opus-5-5");
    assert_eq!(sidecar["effort"], "xhigh");
    assert_eq!(sidecar["ts"].as_i64(), Some(now_s()));
}

/// A régua do antigo `test-statusline-largura.mjs`: lista fixa dos glifos da barra, por code point.
fn ruler(line: &str) -> usize {
    const WIDE: [char; 14] = ['🤖', '📁', '📟', '💬', '💵', '⚡', '📅', '🕐', '⏱', '♻', '👤', '🤝', '⏳', '⚠'];
    const INVISIBLE: [char; 2] = ['\u{fe0f}', '\u{200d}'];
    let mut width = 0;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) && next != '[' {
                    break;
                }
            }
            continue;
        }
        width += if WIDE.contains(&c) { 2 } else if INVISIBLE.contains(&c) { 0 } else { 1 };
    }
    width
}

#[test]
fn wrapping_measures_terminal_columns_not_code_units() {
    let world = World::new();
    for columns in [35usize, 60] {
        let width = columns.to_string();
        let ctx = world.ctx(&[("CP_ENGINE", ENGINE), ("CP_STATUSLINE_NO_REFRESH", "1"), ("COLUMNS", width.as_str())]);
        let out = draw(&ctx, &payload(&world.path("cwd"), 3_120_000));
        for line in out.split('\n') {
            assert!(ruler(line) <= columns, "em {columns} colunas a linha passou: {} {line:?}", ruler(line));
        }
        // Medir certo é para caber, não para picar a barra.
        assert!(out.split('\n').count() <= 3, "em {columns} colunas: {out:?}");
    }
}

fn git(dir: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"])
        .args(args)
        .status()
        .expect("git");
    assert!(status.success(), "git {args:?}");
}

#[test]
fn edited_file_shows_the_dirty_mark_within_five_seconds() {
    let world = World::new();
    let repo = world.path("repo");
    std::fs::create_dir_all(&repo).expect("repo");
    git(&repo, &["init", "-q"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "x"]);
    let input = payload(&repo, 60_000);
    let start = now_ms();

    let first = world.ctx_at(start, &[]);
    assert!(draw(&first, &input).contains("\x1b[32m[main]"));
    assert_eq!(world.spawned(), vec![vec!["--refresh-git".to_owned(), repo.to_string_lossy().into_owned()]]);
    git::refresh(&first, &repo);

    std::fs::write(repo.join("novo.txt"), "x").expect("arquivo");
    assert!(draw(&world.ctx_at(start + 1000, &[]), &input).contains("[main]"), "dentro do prazo vale o cache");
    assert_eq!(world.spawned().len(), 1, "cache fresco não dispara outra cópia");

    let later = world.ctx_at(start + 6000, &[]);
    draw(&later, &input);
    assert_eq!(world.spawned().len(), 2, "vencido, dispara a releitura");
    git::refresh(&later, &repo);
    assert!(draw(&later, &input).contains("\x1b[33m[main*]"));
}

#[test]
fn branch_comes_from_the_worktree_without_git() {
    let world = World::new();
    let main = world.path("main/.git");
    let admin = main.join("worktrees/wt");
    std::fs::create_dir_all(&admin).expect("worktree");
    std::fs::write(main.join("HEAD"), "ref: refs/heads/main\n").expect("HEAD");
    std::fs::write(main.join("packed-refs"), "# pack-refs\nabc123 refs/heads/feat\n").expect("packed");
    std::fs::write(admin.join("HEAD"), "ref: refs/heads/feat\n").expect("HEAD");
    std::fs::write(admin.join("commondir"), "../..\n").expect("commondir");
    let tree = world.path("wt");
    std::fs::create_dir_all(&tree).expect("árvore");
    std::fs::write(tree.join(".git"), format!("gitdir: {}\n", admin.display())).expect(".git");
    assert!(draw(&world.ctx(&[]), &payload(&tree, 60_000)).contains("[feat]"));

    std::fs::write(admin.join("HEAD"), format!("{}\n", "a".repeat(40))).expect("HEAD solto");
    assert!(draw(&world.ctx(&[]), &payload(&tree, 60_000)).contains("[HEAD]"));

    // Branch sem commit: o `rev-parse` falha e o script antigo não mostrava nada.
    std::fs::write(admin.join("HEAD"), "ref: refs/heads/vazia\n").expect("HEAD");
    assert!(!draw(&world.ctx(&[]), &payload(&tree, 60_000)).contains("vazia"));
}

#[test]
fn renamed_session_shows_the_new_name_and_its_peers() {
    let world = World::new();
    let specs = world.path("home/.hangar/session-specs");
    std::fs::create_dir_all(&specs).expect("specs");
    let spec = specs.join(format!("{SESSION_KEY}.json"));
    let vars = [("TMUX", "/tmp/tmux-1000/default,1,0"), ("TMUX_PANE", "%1"), ("CP_SESSION_KEY", SESSION_KEY)];
    std::fs::write(&spec, json!({"key": SESSION_KEY, "name": "antes"}).to_string()).expect("spec");
    assert!(draw(&world.ctx(&vars), &payload(&world.path("cwd"), 60_000)).contains("\x1b[95m📟 antes\x1b[0m"));

    std::fs::write(&spec, json!({"key": SESSION_KEY, "name": "depois"}).to_string()).expect("spec");
    let pairs = world.path("home/.claude/.hangar-pair");
    std::fs::create_dir_all(&pairs).expect("pares");
    std::fs::write(pairs.join("depois.json"), json!({"peers": ["a", "b"]}).to_string()).expect("par");
    let out = draw(&world.ctx(&vars), &payload(&world.path("cwd"), 60_000));
    assert!(out.contains("\x1b[95m📟 depois\x1b[0m \x1b[93m🤝 a,b\x1b[0m"), "{out}");
    assert!(!out.contains("antes"), "{out}");
}

#[test]
fn kubeconfig_with_two_files_takes_the_first_context_set() {
    let world = World::new();
    let (first, second) = (world.path("kube-a"), world.path("kube-b"));
    std::fs::write(&first, "apiVersion: v1\ncurrent-context: \"\"\n").expect("kube");
    std::fs::write(&second, "apiVersion: v1\ncurrent-context: 'Prod-cluster'\n").expect("kube");
    let list = std::env::join_paths([&first, &second]).expect("lista");
    let list = list.to_string_lossy().into_owned();
    let list = list.as_str();
    let out = draw(&world.ctx(&[("KUBECONFIG", list)]), &payload(&world.path("cwd"), 60_000));
    assert!(out.contains("\x1b[5;1;97;41m⚠ Prod-cluster\x1b[0m"), "{out}");

    std::fs::write(&first, "current-context: dev\n").expect("kube");
    let out = draw(&world.ctx(&[("KUBECONFIG", list)]), &payload(&world.path("cwd"), 60_000));
    assert!(out.contains("\x1b[36m⎈ dev\x1b[0m"), "{out}");
    assert!(!out.contains("Prod"), "{out}");

    let out = draw(&world.ctx(&[]), &payload(&world.path("cwd"), 60_000));
    assert!(!out.contains('⎈') && !out.contains("⚠ "), "sem arquivo, sem segmento: {out}");
}

#[test]
fn kubeconfig_comment_is_not_part_of_the_context_and_compact_json_is_read() {
    let world = World::new();
    let file = world.path("kube");
    let file_text = file.to_string_lossy().into_owned();
    let draw_with = |text: &str| {
        std::fs::write(&file, text).expect("kube");
        draw(&world.ctx(&[("KUBECONFIG", file_text.as_str())]), &payload(&world.path("cwd"), 60_000))
    };
    let out = draw_with("current-context: dev # produção\n");
    assert!(out.contains("\x1b[36m⎈ dev\x1b[0m") && !out.contains("⚠ "), "{out}");
    let out = draw_with("current-context: \"dev\" # prod\n");
    assert!(out.contains("\x1b[36m⎈ dev\x1b[0m") && !out.contains("⚠ "), "{out}");
    let out = draw_with(r#"{"apiVersion":"v1","current-context":"prod-a","contexts":[]}"#);
    assert!(out.contains("\x1b[5;1;97;41m⚠ prod-a\x1b[0m"), "{out}");
}

#[test]
fn psmux_session_comes_from_the_port_in_tmux() {
    let world = World::new();
    let data = world.path("psmux");
    std::fs::create_dir_all(&data).expect("pasta do psmux");
    std::fs::write(data.join("a.port"), "50001").expect("porta");
    std::fs::write(data.join("b.port"), "50002\r\n").expect("porta");
    std::fs::write(data.join("b.key"), "50002").expect("chave");
    let port = mux::psmux_port("/tmp/psmux-24036/default,50002,0").expect("porta no TMUX");
    assert_eq!(mux::session_of_port(&data, port), Some("b".to_owned()));
    assert_eq!(mux::session_of_port(&data, 1), None);
    assert_eq!(mux::psmux_port("/tmp/tmux-1000/default"), None);
}

/// Repositório montado à mão na branch `main`, com o cache do sujo já gravado.
fn repo_with_cache(world: &World, ctx: &Context, stamp_ms: i64, dirty: bool) -> (PathBuf, PathBuf) {
    let repo = world.path("repo");
    let dot = repo.join(".git");
    std::fs::create_dir_all(dot.join("refs/heads")).expect("repo");
    std::fs::write(dot.join("HEAD"), "ref: refs/heads/main\n").expect("HEAD");
    std::fs::write(dot.join("refs/heads/main"), format!("{}\n", "a".repeat(40))).expect("ref");
    let cache = git::cache_path(ctx, &dot);
    std::fs::write(&cache, json!({"ts_ms": stamp_ms, "dirty": dirty}).to_string()).expect("cache");
    (repo, cache)
}

#[test]
fn stale_render_never_overwrites_what_the_refresh_wrote() {
    let world = World::new();
    let ctx = world.ctx(&[]);
    let (repo, cache) = repo_with_cache(&world, &ctx, now_ms() - 10_000, true);
    let before = std::fs::read(&cache).expect("cache");
    assert!(draw(&ctx, &payload(&repo, 60_000)).contains("[main*]"), "vencido, mostra o último valor");
    assert_eq!(std::fs::read(&cache).expect("cache"), before, "só a cópia destacada grava o valor");
    draw(&ctx, &payload(&repo, 60_000));
    assert_eq!(world.spawned().len(), 1, "o disparo marcado vale pelo prazo");
    draw(&world.ctx_at(now_ms() + 6000, &[]), &payload(&repo, 60_000));
    assert_eq!(world.spawned().len(), 2, "passado o prazo, dispara de novo");
}

#[test]
fn no_refresh_also_stops_the_git_refresh() {
    let world = World::new();
    let ctx = world.ctx(&[("CP_STATUSLINE_NO_REFRESH", "1")]);
    let (repo, _) = repo_with_cache(&world, &ctx, now_ms() - 10_000, false);
    assert!(draw(&ctx, &payload(&repo, 60_000)).contains("[main]"));
    assert!(world.spawned().is_empty());
}

#[test]
fn render_never_writes_the_quota_cache() {
    let world = World::new();
    let ctx = world.ctx(&[("CP_ENGINE", ENGINE)]);
    let old = json!({"ts": now_s() - 120, "janelas": [{"pct": 42, "reset": now_s() + 3600}]}).to_string();
    std::fs::write(world.usage_cache(), &old).expect("cache");
    assert!(draw(&ctx, &payload(&world.path("cwd"), 60_000)).contains("⚡5h:42%"));
    draw(&ctx, &payload(&world.path("cwd"), 60_000));
    assert_eq!(std::fs::read_to_string(world.usage_cache()).expect("cache"), old);
    assert_eq!(world.spawned(), vec![vec!["--refresh-usage".to_owned(), ENGINE.to_owned()]]);
}

#[test]
fn failed_dispatch_marks_the_quota_chip_until_the_next_try() {
    let world = World::new();
    let now = now_s();
    std::fs::write(world.usage_cache(), json!({"ts": now - 120, "janelas": [{"pct": 42, "reset": now + 3600}]}).to_string())
        .expect("cache");
    let mut ctx = world.ctx(&[("CP_ENGINE", ENGINE)]);
    ctx.spawn = Box::new(|_| Err(std::io::Error::other("barrado")));
    assert!(draw(&ctx, &payload(&world.path("cwd"), 60_000)).contains("⚡5h:42%⚠"));
    assert!(draw(&ctx, &payload(&world.path("cwd"), 60_000)).contains("⚡5h:42%⚠"), "a falha fica no marcador");
}

#[test]
fn quota_reset_without_zone_is_local_time() {
    let world = World::new();
    let mut ctx = world.ctx(&[]);
    ctx.zone = Zone::Fixed(-3 * 3600);
    let found = usage::window(&ctx, Some(&json!(10)), Some(&json!(5)), Some(&json!("2026-07-26T10:00:00"))).expect("janela");
    let expected = chrono::DateTime::parse_from_rfc3339("2026-07-26T13:00:00Z").expect("data").timestamp();
    assert_eq!(found["reset"].as_i64(), Some(expected));
    assert_eq!(found["pct"].as_f64(), Some(50.0));
}

#[test]
fn refresh_result_keeps_the_good_quota_when_the_read_fails() {
    let world = World::new();
    let ctx = world.ctx(&[]);
    usage::store(&ctx, ENGINE, Some(vec![json!({"pct": 10, "reset": null})]), None);
    usage::store(&ctx, ENGINE, None, Some("fora do ar".to_owned()));
    let written: Value = serde_json::from_slice(&std::fs::read(world.usage_cache()).expect("cache")).expect("json");
    assert_eq!(written["ts"].as_i64(), Some(now_s()));
    assert_eq!(written["janelas"][0]["pct"].as_i64(), Some(10));
    assert_eq!(written["erro"], "fora do ar");
    usage::store(&ctx, ENGINE, Some(Vec::new()), None);
    let written: Value = serde_json::from_slice(&std::fs::read(world.usage_cache()).expect("cache")).expect("json");
    assert_eq!((written["janelas"].clone(), written.get("erro")), (json!([]), None), "leitura boa sem cota limpa as de antes");
}

#[test]
fn numbers_follow_javascript() {
    assert_eq!(js::to_fixed(1.25, 1), "1.3");
    assert_eq!(js::to_fixed(1.15, 1), "1.1");
    assert_eq!(js::to_fixed(1.005, 2), "1.00");
    assert_eq!(js::to_fixed(-0.001, 2), "-0.00");
    assert_eq!(js::to_fixed(2.5, 0), "3");
    assert_eq!(js::to_fixed(999.95, 1), "1000.0");
    assert_eq!(js::round(-2.5), -2.0);
    assert_eq!(js::round(0.499_999_999_999_999_94), 0.0);
    assert_eq!(js::number_text(36.0), "36");
}
