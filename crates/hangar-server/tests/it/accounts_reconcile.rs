//! `hangar-server conta` em cada cenário: os construtores montam o estado inicial, e cada teste roda o
//! comando e compara passos, árvore e diário com `accounts_reconcile_cases`. As regras D* abaixo dizem o
//! que a comparação solta de propósito (texto do sistema, ordem de avisos).
use hangar_server::accounts::{AccountKey, Provider};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A espera do comando: cada trava até 120 s.
const EACH: claude_config::Wait = claude_config::Wait::Each(claude_config::LOCK_WAIT);

#[path = "accounts_reconcile_cases.rs"]
mod cases;

// ── construtores ────────────────────────────────────────────────────────────────────────────

type Build = Box<dyn Fn(&Path)>;

/// Arquivo com o modo fixo: o estado inicial não depende do umask de quem roda o teste.
fn put(path: &Path, bytes: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).unwrap();
}
fn mkdirs(path: &Path) { std::fs::create_dir_all(path).unwrap(); }
fn ln(path: &Path, target: impl AsRef<Path>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    symlink(target, path).unwrap();
}
fn rm(path: &Path) {
    let meta = std::fs::symlink_metadata(path).unwrap();
    if meta.is_dir() { std::fs::remove_dir_all(path).unwrap() } else { std::fs::remove_file(path).unwrap() }
}
fn chmod(path: &Path, mode: u32) { std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap(); }
/// mtime da entrada, sem seguir link (a poda da gaveta lê o `lstat`).
fn mtime(path: &Path, secs: i64) {
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    let t = libc::timespec { tv_sec: secs, tv_nsec: 0 };
    let rc = unsafe { libc::utimensat(libc::AT_FDCWD, c.as_ptr(), [t, t].as_ptr(), libc::AT_SYMLINK_NOFOLLOW) };
    assert_eq!(rc, 0, "utimensat {}", path.display());
}
fn fifo(path: &Path) {
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o644) }, 0);
}

/// O HOME de partida da maioria dos cenários.
fn casa(h: &Path) {
    put(&h.join(".claude/skills/falar/SKILL.md"), "oi");
    put(&h.join(".claude/projects/-tmp-x/memory/MEMORY.md"), "m");
    put(&h.join(".claude/settings.json"), r#"{"theme":"dark"}"#);
    put(&h.join(".claude/CLAUDE.md"), "# regras");
    put(&h.join(".claude/.credentials.json"), r#"{"claudeAiOauth":{}}"#);
    put(&h.join(".claude.json"), r#"{"oauthAccount": {"emailAddress": "um@exemplo.com"}, "mcpServers": {"tavily": {}}, "projects": {"/tmp/x": {"allowedTools": ["Bash"]}}}"#);
}

/// Conta carimbada como o `criar` a deixa antes de reconciliar.
fn conta(h: &Path, name: &str) {
    let dir = h.join(format!(".claude-{name}"));
    put(&dir.join(".hangar-conta"), "");
    put(&dir.join(".claude.json"), r#"{"mcpServers": {"tavily": {}}, "projects": {"/tmp/x": {"allowedTools": ["Bash"]}}}"#);
    mkdirs(&dir.join("projects"));
}

fn long_name() -> String { format!("{}.md", "l".repeat(240)) }

// ── cenários ────────────────────────────────────────────────────────────────────────────────

enum Step {
    Cli(Vec<String>),
    Fs(Build),
    /// Roda o comando com a guarda da conta presa em exclusivo por outro processo.
    Busy(Vec<String>),
    /// O `--prep` pelo caminho do servidor, o único que espelha os MCP do `~/.claude.json`.
    Server(Vec<String>),
}

#[derive(Default)]
struct Rules {
    /// D2: na linha `line` do stderr do passo `step` só o texto fixo em volta do erro do sistema conta.
    d2: Vec<(usize, usize, &'static str, &'static str)>,
    /// O texto do sistema muda (D2), o caminho na mensagem não: o trecho variável da linha leva este caminho.
    path: Vec<(usize, usize, &'static str)>,
    /// D3: o comando sai com o código da tabela e uma só linha `hangar-conta:` em português.
    d3: Vec<usize>,
    /// D6: avisos de memória sem ordem, e as `.drift/memory.N` comparadas pelo conteúdo.
    d6: bool,
}

struct Scenario { build: Build, steps: Vec<Step>, env: Vec<(&'static str, &'static str)>, rules: Rules }

fn cli(args: &[&str]) -> Step { Step::Cli(args.iter().map(|a| (*a).to_owned()).collect()) }
fn cli_s(args: Vec<String>) -> Step { Step::Cli(args) }
fn server(args: &[&str]) -> Step { Step::Server(args.iter().map(|a| (*a).to_owned()).collect()) }
fn fs(f: impl Fn(&Path) + 'static) -> Step { Step::Fs(Box::new(f)) }
fn sc(build: impl Fn(&Path) + 'static, steps: Vec<Step>) -> Scenario {
    Scenario { build: Box::new(build), steps, env: vec![], rules: Rules::default() }
}
fn d2(mut s: Scenario, step: usize, line: usize, prefix: &'static str, suffix: &'static str) -> Scenario {
    s.rules.d2.push((step, line, prefix, suffix));
    s
}
fn d3(mut s: Scenario, step: usize) -> Scenario { s.rules.d3.push(step); s }
fn with_path(mut s: Scenario, step: usize, line: usize, path: &str) -> Scenario {
    s.rules.path.push((step, line, Box::leak(path.to_owned().into_boxed_str())));
    s
}

const SYMLINK_SUFFIX: &str = ". No Windows isso exige o Modo Desenvolvedor ligado (Configurações → Sistema → Para \
    desenvolvedores). Sem ele a conta ficaria com uma CÓPIA, que passa a divergir do original sem ninguém perceber.";
const FAILED: &str = "hangar-conta: falha ao executar: ";
/// O aviso de quem não sincronizou por erro do sistema; o resto da conta segue.
const NOT_SYNCED: &str = "hangar-conta: não consegui sincronizar ";
const PREP: [&str; 2] = ["--prep", "conta2"];
const NEW: [&str; 2] = ["--new", "conta2"];

fn shared_plugins(h: &Path, enabled: &str, registry: Option<&str>) {
    put(&h.join(".claude/settings.json"), format!(r#"{{"enabledPlugins": {enabled}}}"#));
    if let Some(registry) = registry { put(&h.join(".claude/plugins/installed_plugins.json"), registry); }
}

#[allow(clippy::too_many_lines)]
fn scenario(name: &str) -> Scenario {
    match name {
        // ── criação (`--new`) ──
        "new_complete" => sc(casa, vec![cli(&NEW), cli(&["--list"])]),
        "new_existing_dir" => sc(|h| { casa(h); mkdirs(&h.join(".claude-conta2")); }, vec![cli(&NEW)]),
        "new_broken_symlink" => sc(|h| { casa(h); ln(&h.join(".claude-conta2"), h.join("nada")); }, vec![cli(&NEW)]),
        "new_invalid_names" => {
            let mut steps: Vec<Step> = ["Conta 2", "conta2\n", "conta/2", "..", &"x".repeat(33), "-abc", "_abc", ""]
                .iter().map(|n| cli(&["--new", n])).collect();
            steps.push(cli_s(vec!["--new".into(), "x".repeat(32)]));
            steps.push(cli(&["--list"]));
            sc(casa, steps)
        }
        "new_without_shared" => sc(|h| put(&h.join(".claude.json"), r#"{"mcpServers": {"tavily": {}}}"#),
            vec![cli(&["--new", "nova"]), cli(&["--list"])]),
        "new_symlink_refused" => {
            let s = sc(|h| { casa(h); put(&h.join(".claude").join(long_name()), "longo"); }, vec![cli(&NEW), cli(&["--list"])]);
            let prefix: &'static str = Box::leak(format!("hangar-conta: não consegui criar o atalho {}: ", long_name()).into_boxed_str());
            let s = with_path(d2(s, 0, 0, prefix, SYMLINK_SUFFIX), 0, 0, &format!("<HOME>/.claude/{}", long_name()));
            with_path(s, 0, 0, &format!("<HOME>/.claude-conta2/{}.hangar-novo.<PID>.<HEX>", long_name()))
        }
        "new_claude_json_truncated" => d2(sc(|h| { casa(h); put(&h.join(".claude.json"), r#"{"oauthAccount": {"emailA"#); },
            vec![cli(&NEW), cli(&["--list"])]), 0, 0, "hangar-conta: não consegui ler o ~/.claude.json pra semear a conta: ", ""),
        "new_claude_json_not_object" => sc(|h| { casa(h); put(&h.join(".claude.json"), "[1, 2, 3]"); }, vec![cli(&NEW)]),
        "new_claude_json_unreadable" => with_path(d2(sc(|h| { casa(h); chmod(&h.join(".claude.json"), 0); }, vec![cli(&NEW)]),
            0, 0, "hangar-conta: não consegui ler o ~/.claude.json pra semear a conta: ", ""), 0, 0, "<HOME>/.claude.json"),
        "new_apelidos" => sc(|h| { casa(h); put(&h.join(".claude/.hangar-apelidos.json"), r#"{"claude:/x": "Nome Bom"}"#); },
            vec![cli(&NEW), fs(|h| put(&h.join(".claude-conta2/.hangar-apelidos.json"), r#"{"claude:/x": "velho"}"#)), cli(&PREP)]),
        "new_without_claude_json" => sc(|h| { casa(h); rm(&h.join(".claude.json")); }, vec![cli(&NEW)]),
        "new_seed_format" => sc(|h| {
            casa(h);
            put(&h.join(".claude.json"), "{\"oauthAccount\": {\"x\": 1}, \"nome\": \"ação ✓ 😀\", \"num\": 1e16, \"meio\": 0.5, \
                \"vazio\": {}, \"lista\": [], \"aninhado\": {\"a\": [1, {\"b\": null}]}, \"ctl\": \"a\\u001fb\\u007f\"}");
        }, vec![cli(&NEW)]),

        // ── lista, ajuda e uso ──
        "list_rules" => sc(|h| {
            casa(h);
            for n in ["b", "a", "10", "Maiuscula"] { conta(h, n); }
            mkdirs(&h.join(".claude-backup"));
            put(&h.join("fora/.hangar-conta"), "");
            ln(&h.join(".claude-evil"), h.join("fora"));
            conta(h, "pend");
            put(&h.join(".claude-pend/.hangar-account-pending"), "");
            mkdirs(&h.join(".claude-markdir/.hangar-conta"));
            put(&h.join("marcador"), "");
            mkdirs(&h.join(".claude-marklink"));
            ln(&h.join(".claude-marklink/.hangar-conta"), h.join("marcador"));
            put(&h.join(".claude-arquivo"), "");
        }, vec![cli(&["--list"])]),
        "list_empty" => sc(|_| {}, vec![cli(&["--list"])]),
        "help_flags" => sc(|_| {}, vec![cli(&["--help"]), cli(&["-h"])]),
        "usage_errors" => {
            sc(|_| {}, vec![cli(&[]), cli(&["--list", "x"]), cli(&["--prep"]), cli(&["--prep", "a", "b", "c"]),
                cli(&["--new", "a", "b"]), cli(&["--bogus"]), cli(&["--help", "x"])])
        }

        // ── reconciliação (`--prep`) ──
        "prep_fresh_idempotent" => sc(|h| { casa(h); conta(h, "conta2"); }, vec![cli(&PREP), cli(&PREP)]),
        "prep_project_new" => sc(|h| { casa(h); conta(h, "conta2"); }, vec![cli(&["--prep", "conta2", "-home-jefferson-novo"])]),
        "prep_project_invalid" => sc(|h| { casa(h); conta(h, "conta2"); },
            ["/tmp/fora", "../../fora", "a/b", "a\\b", ""].iter().map(|p| cli(&["--prep", "conta2", p])).collect()),
        "prep_settings_copy" => sc(casa, vec![cli(&NEW), fs(|h| put(&h.join(".claude-conta2/settings.json"), r#"{"stripped": true}"#)), cli(&PREP)]),
        "prep_mirror_principal_wins" => sc(casa, vec![cli(&NEW), fs(|h| {
            put(&h.join(".claude/settings.json"), r#"{"theme":"dark","enabledPlugins":{"superpowers@oficial":true}}"#);
            put(&h.join(".claude-conta2/settings.json"), r#"{"theme":"light","enabledPlugins":{"velho@x":true},"model":"opus"}"#);
        }), cli(&PREP)]),
        "prep_plugin_from_account" => sc(casa, vec![cli(&NEW), fs(|h| {
            put(&h.join(".claude/settings.json"), r#"{"enabledPlugins":{"ecc@x":true,"humanizer@x":false}}"#);
            put(&h.join(".claude-conta2/settings.json"), r#"{"enabledPlugins":{"ecc@x":true,"humanizer@x":true,"novo@x":true}}"#);
        }), cli(&PREP), cli(&PREP), fs(|h| put(&h.join(".claude/settings.json"),
            r#"{"enabledPlugins":{"ecc@x":true,"humanizer@x":false,"outro@x":true}}"#)), cli(&PREP)]),
        "prep_mcp_mirror" => sc(casa, vec![cli(&NEW), fs(|h| {
            put(&h.join(".claude.json"), r#"{"oauthAccount": {"emailAddress": "um@exemplo.com"}, "mcpServers": {"tavily": {"url": "nova"}, "context7": {}}}"#);
            put(&h.join(".claude-conta2/.claude.json"), r#"{"mcpServers": {"tavily": {}, "so-da-conta": {}}, "projects": {"/tmp/x": {"allowedTools": ["Bash", "Edit"]}}}"#);
        }), server(&PREP), server(&PREP)]),
        "prep_mirror_warns_changed_key" => sc(casa, vec![cli(&NEW), fs(|h| {
            put(&h.join(".claude/settings.json"), r#"{"theme":"dark","outputStyle":"Concise"}"#);
            put(&h.join(".claude-conta2/settings.json"), r#"{"theme":"light"}"#);
        }), cli(&PREP), cli(&PREP)]),
        "prep_absent_key_kept" => sc(casa, vec![cli(&NEW),
            fs(|h| put(&h.join(".claude-conta2/settings.json"), r#"{"enabledPlugins":{"superpowers@oficial":true}}"#)), cli(&PREP)]),
        "prep_settings_old_symlink" => sc(casa, vec![cli(&NEW), fs(|h| {
            rm(&h.join(".claude-conta2/settings.json"));
            ln(&h.join(".claude-conta2/settings.json"), h.join(".claude/settings.json"));
        }), cli(&PREP)]),
        "prep_dir_appears_later" => sc(casa, vec![cli(&NEW), fs(|h| mkdirs(&h.join(".claude/plugins"))), cli(&PREP)]),
        "prep_runtime_stays_local" => sc(casa, vec![cli(&NEW), fs(|h| {
            mkdirs(&h.join(".claude/telemetry"));
            put(&h.join(".claude/.last-update-result.json"), "{}");
            ln(&h.join(".claude-conta2/telemetry"), h.join(".claude/telemetry"));
        }), cli(&PREP), fs(|h| {
            mkdirs(&h.join(".claude-conta2/telemetry"));
            put(&h.join(".claude-conta2/.last-update-result.json"), r#"{"local": 1}"#);
        }), cli(&PREP)]),
        "prep_runtime_links_elsewhere" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            for d in ["sessions", "feedback", "image-cache"] { mkdirs(&h.join(".claude").join(d)); }
            put(&h.join(".claude/.hangar-models.json"), "{}");
            mkdirs(&h.join("fora1"));
            put(&h.join("fora2.json"), "{}");
            ln(&h.join(".claude-conta2/sessions"), h.join("fora1"));
            ln(&h.join(".claude-conta2/.hangar-models.json"), h.join("fora2.json"));
            ln(&h.join(".claude-conta2/feedback"), h.join(".claude/feedback"));
            ln(&h.join(".claude-conta2/image-cache"), h.join(".claude/image-cache"));
        }, vec![cli(&PREP)]),
        "prep_dead_link_pruned" => sc(casa, vec![cli(&NEW), fs(|h| rm(&h.join(".claude/CLAUDE.md"))), cli(&PREP)]),
        "prep_local_change_goes_up" => sc(casa, vec![cli(&NEW), fs(|h| {
            rm(&h.join(".claude-conta2/CLAUDE.md"));
            put(&h.join(".claude-conta2/CLAUDE.md"), "# regras editadas");
        }), cli(&PREP)]),
        "prep_local_identical" => sc(casa, vec![cli(&NEW), fs(|h| {
            rm(&h.join(".claude-conta2/CLAUDE.md"));
            put(&h.join(".claude-conta2/CLAUDE.md"), "# regras");
        }), cli(&PREP)]),
        "prep_drift_cap" => {
            let mut steps = vec![cli(&NEW)];
            for i in 0..5 {
                steps.push(fs(move |h| {
                    let skills = h.join(".claude-conta2/skills");
                    rm(&skills);
                    put(&skills.join("versao.txt"), i.to_string());
                    mtime(&skills, 1_700_000_000 + i);
                }));
                steps.push(cli(&PREP));
            }
            sc(casa, steps)
        }
        "prep_not_an_account" => sc(|h| { casa(h); mkdirs(&h.join(".claude-backup")); }, vec![cli(&["--prep", "backup"])]),
        "prep_file_vs_dir_drawer" => sc(casa, vec![cli(&NEW), fs(|h| {
            put(&h.join(".claude-conta2/hooks"), "dado do usuário");
            mkdirs(&h.join(".claude/hooks"));
        }), cli(&PREP)]),
        "prep_unexpected_symlink" => sc(casa, vec![cli(&NEW), fs(|h| {
            put(&h.join("segredo.txt"), "dado externo");
            rm(&h.join(".claude-conta2/CLAUDE.md"));
            ln(&h.join(".claude-conta2/CLAUDE.md"), h.join("segredo.txt"));
        }), cli(&PREP)]),
        "prep_drift_symlink" => sc(casa, vec![cli(&NEW), fs(|h| {
            put(&h.join("fora/sentinela.txt"), "intacto");
            ln(&h.join(".claude-conta2/.drift"), h.join("fora"));
            rm(&h.join(".claude-conta2/skills"));
            mkdirs(&h.join(".claude-conta2/skills"));
        }), cli(&PREP)]),
        "prep_drift_is_file" => sc(casa, vec![cli(&NEW), fs(|h| {
            put(&h.join(".claude-conta2/.drift"), "não é pasta");
            rm(&h.join(".claude-conta2/skills"));
            mkdirs(&h.join(".claude-conta2/skills"));
        }), cli(&PREP)]),
        "prep_root_symlink" => sc(|h| { casa(h); put(&h.join("fora/.hangar-conta"), ""); ln(&h.join(".claude-evil"), h.join("fora")); },
            vec![cli(&["--list"]), cli(&["--prep", "evil"])]),
        "prep_memory_local_drawer" => sc(casa, vec![cli(&NEW), fs(|h| {
            let memo = h.join(".claude-conta2/projects/-tmp-x/memory");
            rm(&memo);
            put(&memo.join("MEMORY.md"), "local");
        }), cli(&PREP)]),
        "prep_memory_project_removed" => sc(casa, vec![cli(&NEW), fs(|h| rm(&h.join(".claude/projects/-tmp-x"))), cli(&PREP)]),
        "prep_tmp_name_user_file" => sc(casa, vec![cli(&NEW), fs(|h| {
            rm(&h.join(".claude-conta2/skills"));
            put(&h.join(".claude-conta2/skills.hangar-novo"), "dado do usuário");
        }), cli(&PREP)]),
        "prep_drift_cap_per_origin" => {
            let mut steps = vec![cli(&["--new", "gaveta"]), fs(|h| {
                let plugins = h.join(".claude-gaveta/plugins");
                rm(&plugins);
                put(&plugins.join("meu.json"), "unico");
            }), cli(&["--prep", "gaveta"])];
            for i in 0..4 {
                steps.push(fs(move |h| {
                    let skills = h.join(".claude-gaveta/skills");
                    rm(&skills);
                    put(&skills.join(format!("v{i}.md")), i.to_string());
                    mtime(&skills, 1_700_000_100 + i);
                }));
                steps.push(cli(&["--prep", "gaveta"]));
            }
            sc(|h| { casa(h); mkdirs(&h.join(".claude/plugins")); }, steps)
        }
        "prep_plugins_warnings" => sc(casa, vec![cli(&NEW), fs(|h| {
            let pasta = h.join(".claude/plugins/cache/oficial/ecc/1.0");
            mkdirs(&pasta);
            put(&h.join(".claude/plugins/installed_plugins.json"), json!({"version": 2, "plugins": {
                "ecc@oficial": [{"scope": "user", "installPath": pasta}],
                "sumiu@oficial": [{"scope": "user", "installPath": pasta.parent().unwrap().join("nada")}]}}).to_string());
            put(&h.join(".claude/settings.json"), r#"{"enabledPlugins": {"ecc@oficial": true, "sumiu@oficial": true, "superpowers@oficial": true, "desligado@oficial": false}}"#);
        }), cli(&PREP)]),
        "prep_no_plugins_silent" => sc(casa, vec![cli(&NEW), cli(&PREP)]),
        "prep_invalid_name" => sc(casa, vec![cli(&["--prep", "Conta"]), cli(&["--prep", "a/b"]), cli(&["--prep", ""]),
            cli(&["--prep", "conta2\n"])]),
        "prep_name_32_chars" => sc(|h| { casa(h); conta(h, &"a".repeat(32)); },
            vec![cli_s(vec!["--prep".into(), "a".repeat(32)]), cli_s(vec!["--prep".into(), "a".repeat(33)])]),
        "prep_pending_account" => sc(|h| { casa(h); conta(h, "conta2"); put(&h.join(".claude-conta2/.hangar-account-pending"), ""); },
            vec![cli(&PREP)]),
        "prep_marker_symlink_or_dir" => sc(|h| {
            casa(h);
            put(&h.join("marcador"), "");
            mkdirs(&h.join(".claude-x"));
            ln(&h.join(".claude-x/.hangar-conta"), h.join("marcador"));
            mkdirs(&h.join(".claude-y/.hangar-conta"));
        }, vec![cli(&["--prep", "x"]), cli(&["--prep", "y"])]),
        "prep_shared_missing" => with_path(d2(sc(|h| conta(h, "conta2"), vec![cli(&PREP)]), 0, 0, NOT_SYNCED, ""), 0, 0, "<HOME>/.claude"),
        "prep_shared_is_file" => with_path(d2(sc(|h| { put(&h.join(".claude"), "arquivo"); conta(h, "conta2"); }, vec![cli(&PREP)]),
            0, 0, NOT_SYNCED, ""), 0, 0, "<HOME>/.claude"),
        "prep_guard_busy" => sc(|h| { casa(h); conta(h, "conta2"); }, vec![Step::Busy(PREP.map(str::to_owned).into())]),
        "prep_symlink_refused" => {
            let s = sc(|h| { casa(h); conta(h, "conta2"); put(&h.join(".claude").join(long_name()), "longo"); }, vec![cli(&PREP)]);
            let prefix: &'static str = Box::leak(format!("hangar-conta: não consegui criar o atalho {}: ", long_name()).into_boxed_str());
            let s = with_path(d2(s, 0, 0, prefix, SYMLINK_SUFFIX), 0, 0, &format!("<HOME>/.claude/{}", long_name()));
            with_path(s, 0, 0, &format!("<HOME>/.claude-conta2/{}.hangar-novo.<PID>.<HEX>", long_name()))
        }
        "prep_account_readonly" => {
            let s = d2(sc(|h| { casa(h); conta(h, "conta2"); chmod(&h.join(".claude-conta2"), 0o555); }, vec![cli(&PREP)]),
                0, 0, "hangar-conta: não consegui criar o atalho CLAUDE.md: ", SYMLINK_SUFFIX);
            let s = with_path(with_path(s, 0, 0, "<HOME>/.claude/CLAUDE.md"), 0, 0, "<HOME>/.claude-conta2/CLAUDE.md.hangar-novo.<PID>.<HEX>");
            let s = with_path(d2(s, 0, 1, "hangar-conta: não consegui criar o atalho skills: ", SYMLINK_SUFFIX), 0, 1, "<HOME>/.claude/skills");
            with_path(d2(s, 0, 2, NOT_SYNCED, ""), 0, 2, "<HOME>/.claude-conta2/settings.json")
        }

        // ── settings.json ──
        "settings_principal_invalid" => d2(sc(|h| { casa(h); conta(h, "conta2"); put(&h.join(".claude-conta2/settings.json"), "{}");
            put(&h.join(".claude/settings.json"), "{bad"); }, vec![cli(&PREP)]),
            0, 0, "hangar-conta: não consegui espelhar o settings.json pra conta: ", ""),
        "settings_copy_invalid" => d2(sc(|h| { casa(h); conta(h, "conta2"); put(&h.join(".claude-conta2/settings.json"), "{bad"); },
            vec![cli(&PREP)]), 0, 0, "hangar-conta: não consegui espelhar o settings.json pra conta: ", ""),
        "settings_not_object" => sc(|h| { casa(h); conta(h, "conta2"); put(&h.join(".claude-conta2/settings.json"), "{}");
            put(&h.join(".claude/settings.json"), "[1]"); }, vec![cli(&PREP), fs(|h| {
            put(&h.join(".claude/settings.json"), "{}");
            put(&h.join(".claude-conta2/settings.json"), "\"texto\"");
        }), cli(&PREP)]),
        "settings_bom" => d2(sc(|h| { casa(h); conta(h, "conta2"); put(&h.join(".claude-conta2/settings.json"), "{}");
            put(&h.join(".claude/settings.json"), "\u{feff}{\"theme\":\"dark\"}"); }, vec![cli(&PREP)]),
            0, 0, "hangar-conta: não consegui espelhar o settings.json pra conta: ", ""),
        "settings_principal_missing_copy_invalid" => d2(sc(|h| { casa(h); conta(h, "conta2"); rm(&h.join(".claude/settings.json"));
            put(&h.join(".claude-conta2/settings.json"), "{bad"); }, vec![cli(&PREP)]),
            0, 0, "hangar-conta: não consegui ler o settings.json da conta: ", ""),
        "settings_principal_missing" => sc(|h| { casa(h); conta(h, "conta2"); rm(&h.join(".claude/settings.json")); }, vec![cli(&PREP)]),
        "settings_principal_corrupt_seeded" => d2(sc(|h| { casa(h); conta(h, "conta2"); put(&h.join(".claude/settings.json"), "{bad"); },
            vec![cli(&PREP)]), 0, 0, "hangar-conta: não consegui ler o settings.json principal: ", ""),
        "settings_dead_old_link" => sc(|h| { casa(h); conta(h, "conta2"); rm(&h.join(".claude/settings.json"));
            ln(&h.join(".claude-conta2/settings.json"), h.join(".claude/settings.json")); }, vec![cli(&PREP)]),
        "settings_link_elsewhere" => sc(|h| { casa(h); conta(h, "conta2"); put(&h.join("outro.json"), r#"{"x": 1}"#);
            ln(&h.join(".claude-conta2/settings.json"), h.join("outro.json")); }, vec![cli(&PREP)]),
        "settings_copy_is_dir" => with_path(d2(sc(|h| { casa(h); conta(h, "conta2"); mkdirs(&h.join(".claude-conta2/settings.json")); },
            vec![cli(&PREP)]), 0, 0, "hangar-conta: não consegui espelhar o settings.json pra conta: ", ""),
            0, 0, "<HOME>/.claude-conta2/settings.json"),
        "settings_copy_unreadable" => with_path(d2(sc(|h| { casa(h); conta(h, "conta2"); put(&h.join(".claude-conta2/settings.json"), "{}");
            chmod(&h.join(".claude-conta2/settings.json"), 0); }, vec![cli(&PREP)]),
            0, 0, "hangar-conta: não consegui espelhar o settings.json pra conta: ", ""), 0, 0, "<HOME>/.claude-conta2/settings.json"),
        "settings_loose_equality" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            put(&h.join(".claude/settings.json"), r#"{"a": 1, "b": true, "c": 0, "d": [1.0, {"x": false}], "e": {"k": 2, "j": 1}, "f": -0.0}"#);
            put(&h.join(".claude-conta2/settings.json"), r#"{"e": {"j": 1.0, "k": 2}, "d": [1, {"x": 0}], "c": false, "b": 1, "a": 1.0, "f": 0, "extra": 1}"#);
        }, vec![cli(&PREP)]),
        "settings_format" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            put(&h.join(".claude/settings.json"), "{\"theme\": \"dark\", \"num\": 1e16, \"small\": 1e-05, \"half\": 1.5, \"neg0\": -0.0, \
                \"big\": 12345678901234567890, \"int\": 10, \"txt\": \"ação ✓ 😀\", \"ctl\": \"a\\u001fb\\tc\\u007fd\\u2028e\\\"f\\\\g\", \
                \"empty\": {}, \"list\": [], \"nested\": {\"a\": [1, {\"b\": null}], \"c\": true}, \"model\": \"opus\"}");
            put(&h.join(".claude-conta2/settings.json"), r#"{"model": "sonnet", "extra": "só da conta", "theme": "light"}"#);
        }, vec![cli(&PREP)]),
        "settings_duplicate_keys" => sc(|h| { casa(h); conta(h, "conta2"); put(&h.join(".claude-conta2/settings.json"), "{}");
            put(&h.join(".claude/settings.json"), r#"{"a": 1, "b": 2, "a": 3}"#); }, vec![cli(&PREP)]),
        "settings_enabled_plugins_shapes" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            put(&h.join(".claude/settings.json"), r#"{"enabledPlugins": {"a@x": true, "b@x": false}}"#);
            put(&h.join(".claude-conta2/settings.json"), r#"{"enabledPlugins": ["lista"]}"#);
        }, vec![cli(&PREP), fs(|h| put(&h.join(".claude/settings.json"), r#"{"enabledPlugins": null}"#)), cli(&PREP),
            fs(|h| {
                put(&h.join(".claude-conta2/settings.json"), r#"{"enabledPlugins": {"a@x": true}}"#);
                put(&h.join(".claude/settings.json"), r#"{"enabledPlugins": {"a@x": true, "c@x": true}}"#);
            }), cli(&PREP)]),
        "settings_lone_surrogate_equal" => sc(|h| { casa(h); conta(h, "conta2");
            put(&h.join(".claude/settings.json"), r#"{"x": "\ud800"}"#);
            put(&h.join(".claude-conta2/settings.json"), r#"{"x": "\ud800", "y": 1}"#); }, vec![cli(&PREP)]),

        // ── ~/.claude.json: o espelho é do servidor, o `--prep` de terminal não espelha ──
        "mcp_copy_missing" => sc(|h| { casa(h); conta(h, "conta2"); rm(&h.join(".claude-conta2/.claude.json")); },
            vec![server(&PREP), fs(|h| { rm(&h.join(".claude.json")); put(&h.join(".claude-conta2/.claude.json"), "{\"mcpServers\": {}}"); }), server(&PREP)]),
        "mcp_principal_invalid" => d2(sc(|h| { casa(h); conta(h, "conta2"); put(&h.join(".claude.json"), "{bad"); }, vec![server(&PREP)]),
            0, 0, "hangar-conta: não consegui espelhar o ~/.claude.json pra conta: ", ""),
        "mcp_not_object" => sc(|h| { casa(h); conta(h, "conta2"); put(&h.join(".claude.json"), "[1]"); }, vec![server(&PREP)]),
        "mcp_principal_empty_or_not_dict" => sc(|h| { casa(h); conta(h, "conta2"); put(&h.join(".claude.json"), r#"{"mcpServers": {}}"#); },
            vec![server(&PREP), fs(|h| put(&h.join(".claude.json"), r#"{"mcpServers": ["x"]}"#)), server(&PREP),
                fs(|h| put(&h.join(".claude.json"), r#"{"outra": 1}"#)), server(&PREP)]),
        "mcp_copy_not_dict" => sc(|h| { casa(h); conta(h, "conta2");
            put(&h.join(".claude-conta2/.claude.json"), r#"{"mcpServers": null, "projects": {}}"#); }, vec![server(&PREP)]),
        "mcp_format" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            put(&h.join(".claude.json"), r#"{"mcpServers": {"novo": {"url": "x"}, "tavily": {}}}"#);
            put(&h.join(".claude-conta2/.claude.json"), "{\"nome\": \"ação ✓ 😀\", \"num\": 1e16, \"meio\": 0.5, \"vazio\": {}, \
                \"lista\": [], \"mcpServers\": {\"tavily\": {\"velho\": true}}, \"z\": {\"a\": [1, {\"b\": null}]}}");
        }, vec![server(&PREP)]),
        "mcp_loose_equality" => sc(|h| { casa(h); conta(h, "conta2");
            put(&h.join(".claude.json"), r#"{"mcpServers": {"x": {"n": 1, "b": true}}}"#);
            put(&h.join(".claude-conta2/.claude.json"), r#"{"mcpServers": {"x": {"b": 1, "n": 1.0}}}"#); }, vec![server(&PREP)]),
        "mcp_lone_surrogate" => sc(|h| { casa(h); conta(h, "conta2");
            put(&h.join(".claude.json"), r#"{"mcpServers": {"novo": {}}}"#);
            put(&h.join(".claude-conta2/.claude.json"), r#"{"projects": {"/p": {"t": "\udc80"}}, "mcpServers": {}}"#); }, vec![server(&PREP)]),
        "mcp_bom" => d2(sc(|h| { casa(h); conta(h, "conta2");
            put(&h.join(".claude-conta2/.claude.json"), "\u{feff}{\"mcpServers\": {}}"); }, vec![server(&PREP)]),
            0, 0, "hangar-conta: não consegui espelhar o ~/.claude.json pra conta: ", ""),

        // ── plugins ──
        "plugins_registry_unreadable" => with_path(d2(sc(|h| { casa(h); conta(h, "conta2");
            shared_plugins(h, r#"{"a@x": true}"#, Some(r#"{"plugins": {}}"#)); chmod(&h.join(".claude/plugins/installed_plugins.json"), 0); },
            vec![cli(&PREP)]), 0, 0, "hangar-conta: plugins: não consegui ler <HOME>/.claude/plugins/installed_plugins.json: ", ""),
            0, 0, "<HOME>/.claude/plugins/installed_plugins.json"),
        "plugins_registry_invalid" => d2(sc(|h| { casa(h); conta(h, "conta2"); shared_plugins(h, r#"{"a@x": true}"#, Some("{bad")); },
            vec![cli(&PREP)]), 0, 0, "hangar-conta: plugins: não consegui ler <HOME>/.claude/plugins/installed_plugins.json: ", ""),
        "plugins_registry_not_object" => d3(sc(|h| { casa(h); conta(h, "conta2"); shared_plugins(h, r#"{"a@x": true}"#, Some("[1]")); },
            vec![cli(&PREP)]), 0),
        "plugins_entry_not_dict" => d3(sc(|h| { casa(h); conta(h, "conta2");
            shared_plugins(h, r#"{"a@x": true}"#, Some(r#"{"plugins": {"a@x": ["texto"]}}"#)); }, vec![cli(&PREP)]), 0),
        "plugins_install_path_number" => d3(sc(|h| { casa(h); conta(h, "conta2");
            shared_plugins(h, r#"{"a@x": true}"#, Some(r#"{"plugins": {"a@x": [{"installPath": 5}]}}"#)); }, vec![cli(&PREP)]), 0),
        "plugins_install_path_shapes" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            mkdirs(&h.join("rel-existe"));
            mkdirs(&h.join("abs"));
            let registry = json!({"plugins": {
                "a@x": [{"installPath": 0}, {"installPath": ""}, {}, {"installPath": null}, {"installPath": false}, {"installPath": []}, {"installPath": {}}],
                "b@x": [{"installPath": "rel-existe"}], "c@x": [{"installPath": "rel-falta"}],
                "d@x": [{"installPath": h.join("abs")}, {"installPath": h.join("sumiu")}], "e@x": []}});
            shared_plugins(h, r#"{"a@x": true, "b@x": true, "c@x": true, "d@x": true, "e@x": true}"#, Some(&registry.to_string()));
        }, vec![cli(&PREP)]),
        "plugins_enabled_shapes" => sc(|h| { casa(h); conta(h, "conta2"); shared_plugins(h, r#"["a@x"]"#, None); },
            vec![cli(&PREP), fs(|h| shared_plugins(h,
                r#"{"h@x": {}, "a@x": "false", "b@x": 0, "c@x": null, "d@x": "", "e@x": [], "f@x": 1, "g@x": ["x"], "i@x": 0.0, "j@x": 0.5}"#, None)),
                cli(&PREP)]),
        "plugins_list_truthy" => d3(sc(|h| { casa(h); conta(h, "conta2"); shared_plugins(h, r#"{"a@x": true}"#, Some(r#"{"plugins": ["x"]}"#)); },
            vec![cli(&PREP)]), 0),
        "plugins_list_falsy" => sc(|h| { casa(h); conta(h, "conta2"); shared_plugins(h, r#"{"a@x": true}"#, Some(r#"{"plugins": []}"#)); },
            vec![cli(&PREP), fs(|h| put(&h.join(".claude/plugins/installed_plugins.json"), r#"{"plugins": null, "x": 1}"#)), cli(&PREP)]),
        "plugins_seeded_not_object" => d3(sc(|h| { casa(h); conta(h, "conta2"); put(&h.join(".claude/settings.json"), "[1]"); },
            vec![cli(&PREP)]), 0),

        // ── atalhos, gaveta e memória ──
        "shared_dead_link" => sc(|h| { casa(h); conta(h, "conta2"); ln(&h.join(".claude/morto"), h.join("nada")); }, vec![cli(&PREP), cli(&PREP)]),
        "user_dead_link_pruned" => sc(|h| { casa(h); conta(h, "conta2"); put(&h.join("arquivo"), "x");
            ln(&h.join(".claude-conta2/meu-link"), h.join("nada")); ln(&h.join(".claude-conta2/vivo"), h.join("arquivo")); }, vec![cli(&PREP)]),
        "drift_slot_reuse" => sc(|h| { casa(h); conta(h, "conta2");
            put(&h.join(".claude-conta2/.drift/skills.1"), "1"); put(&h.join(".claude-conta2/.drift/skills.3"), "3");
            mkdirs(&h.join(".claude-conta2/skills")); }, vec![cli(&PREP)]),
        "drift_slot_dead_link_file" => sc(|h| { casa(h); conta(h, "conta2"); mkdirs(&h.join(".claude/hooks"));
            ln(&h.join(".claude-conta2/.drift/hooks.1"), h.join("nada")); put(&h.join(".claude-conta2/hooks"), "meu"); }, vec![cli(&PREP)]),
        "drift_slot_dead_link_dir" => with_path(d2(sc(|h| { casa(h); conta(h, "conta2");
            ln(&h.join(".claude-conta2/.drift/skills.1"), h.join("nada")); put(&h.join(".claude-conta2/skills/a.md"), "meu"); },
            vec![cli(&PREP)]), 0, 0, FAILED, ""), 0, 0, "<HOME>/.claude-conta2/.drift/skills.1"),
        "drift_unicode_digit" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            let drift = h.join(".claude-conta2/.drift");
            for (n, t) in [("skills.1", 2_000_000_000), ("skills.2", 2_000_000_000), ("skills.²", 1_000)] {
                put(&drift.join(n), n);
                mtime(&drift.join(n), t);
            }
            put(&h.join(".claude-conta2/skills/novo.md"), "novo");
            mtime(&h.join(".claude-conta2/skills"), 2_100_000_000);
        }, vec![cli(&PREP)]),
        "drift_just_moved_pruned" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            mkdirs(&h.join(".claude/hooks"));
            for n in 1..=3 {
                let p = h.join(format!(".claude-conta2/.drift/hooks.{n}"));
                put(&p, n.to_string());
                mtime(&p, 2_000_000_000);
            }
            put(&h.join(".claude-conta2/hooks"), "velho");
            mtime(&h.join(".claude-conta2/hooks"), 1_000_000_000);
        }, vec![cli(&PREP)]),
        "top_order" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            for n in ["B.md", "Z.md", "_x.md", "a.md", "é.md"] {
                put(&h.join(".claude").join(n), "principal");
                put(&h.join(".claude-conta2").join(n), format!("conta {n}"));
            }
        }, vec![cli(&PREP)]),
        "fifo_goes_to_drift" => sc(|h| { casa(h); conta(h, "conta2"); fifo(&h.join(".claude-conta2/CLAUDE.md")); }, vec![cli(&PREP)]),
        "memory_cases" => {
            let mut s = sc(|h| {
                casa(h);
                conta(h, "conta2");
                mkdirs(&h.join(".claude/projects/-sem-memoria"));
                put(&h.join(".claude/projects/-link-errado/memory/MEMORY.md"), "le");
                put(&h.join(".claude/projects/-arquivo/memory/MEMORY.md"), "ar");
                mkdirs(&h.join("outro"));
                ln(&h.join(".claude-conta2/projects/-link-errado/memory"), h.join("outro"));
                put(&h.join(".claude-conta2/projects/-arquivo/memory"), "x");
                put(&h.join(".claude-conta2/projects/-removido/memory/MEMORY.md"), "fica");
            }, vec![cli(&PREP), cli(&PREP)]);
            s.rules.d6 = true;
            s
        }
        "memory_local_project_is_file" => with_path(d2(sc(|h| { casa(h); conta(h, "conta2"); put(&h.join(".claude-conta2/projects/-tmp-x"), "x"); },
            vec![cli(&PREP)]), 0, 0, NOT_SYNCED, ""), 0, 0, "<HOME>/.claude-conta2/projects/-tmp-x"),
        "shared_pending_marker" => sc(|h| { casa(h); conta(h, "conta2"); put(&h.join(".claude/.hangar-account-pending"), ""); },
            vec![cli(&PREP), cli(&PREP), cli(&["--list"])]),
        "relative_link_kept" => sc(|h| { casa(h); conta(h, "conta2"); }, vec![cli(&PREP), fs(|h| {
            rm(&h.join(".claude-conta2/skills"));
            ln(&h.join(".claude-conta2/skills"), "../.claude/skills");
        }), cli(&PREP)]),
        "link_loop_drawer" => sc(|h| { casa(h); conta(h, "conta2"); ln(&h.join(".claude-conta2/CLAUDE.md"), "CLAUDE.md"); }, vec![cli(&PREP)]),
        // B1 (reproduzido até o conserto): runtime do CLI fora da lista vai para a gaveta ou sobe.
        "b1_runtime_not_listed" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            mkdirs(&h.join(".claude/.claude.json.lock"));
            put(&h.join(".claude/mcp-needs-auth-cache.json"), "{}");
            mkdirs(&h.join(".claude-conta2/.claude.json.lock"));
            put(&h.join(".claude-conta2/mcp-needs-auth-cache.json"), r#"{"conta": 1}"#);
        }, vec![cli(&PREP)]),
        // B3 (mantido): a memória de todos os projetos divide o mesmo teto da gaveta.
        "b3_memory_shared_bucket" => {
            let mut s = sc(|h| {
                casa(h);
                conta(h, "conta2");
                for (i, p) in ["-p1", "-p2", "-p3", "-p4"].iter().enumerate() {
                    put(&h.join(format!(".claude/projects/{p}/memory/MEMORY.md")), *p);
                    let local = h.join(format!(".claude-conta2/projects/{p}/memory"));
                    put(&local.join("MEMORY.md"), format!("local {p}"));
                    mtime(&local, 1_900_000_000 + i as i64);
                }
            }, vec![cli(&PREP)]);
            s.rules.d6 = true;
            s
        }
        "prep_ignores_claude_config_dir" => Scenario { env: vec![("CLAUDE_CONFIG_DIR", "<HOME>/outra")], ..sc(|h| {
            casa(h);
            conta(h, "conta2");
            put(&h.join("outra/settings.json"), r#"{"theme":"outra"}"#);
            put(&h.join("outra/so-da-outra.md"), "x");
        }, vec![cli(&PREP)]) },
        "drift_prunes_link_entry" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            mkdirs(&h.join(".claude/hooks"));
            let drift = h.join(".claude-conta2/.drift");
            // A entrada mais velha é um link vivo: a poda lê o mtime dele (lstat) e apaga o link, não o alvo.
            put(&h.join("alvo-do-link"), "fica");
            mtime(&h.join("alvo-do-link"), 2_100_000_000);
            ln(&drift.join("hooks.1"), h.join("alvo-do-link"));
            mtime(&drift.join("hooks.1"), 1_000);
            for n in 2..=4 {
                put(&drift.join(format!("hooks.{n}")), n.to_string());
                mtime(&drift.join(format!("hooks.{n}")), 2_000_000_000 + n);
            }
            put(&h.join(".claude-conta2/hooks"), "novo");
            mtime(&h.join(".claude-conta2/hooks"), 2_000_000_100);
        }, vec![cli(&PREP)]),
        "never_link_names" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            for n in [".claude.json", ".hangar-conta", ".hangar-apelidos.json"] { put(&h.join(".claude").join(n), "{}"); }
            mkdirs(&h.join(".claude/.drift"));
        }, vec![cli(&PREP)]),

        // ── lacunas da conferência ──
        // C48/Q35: a guarda ocupada responde antes de saber que a conta não existe.
        "prep_absent_guard_busy" => sc(casa, vec![Step::Busy(vec!["--prep".into(), "naoexiste".into()])]),
        // C93/Q30/C113/C130: o `~/.claude/CLAUDE.md` é atalho para os dotfiles (0600); a mudança da conta vai para
        // o arquivo deles, e o settings.json 0600 da conta é regravado pelo espelho.
        "prep_shared_link_and_modes" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            rm(&h.join(".claude/CLAUDE.md"));
            put(&h.join("dotfiles/CLAUDE.md"), "# regras");
            chmod(&h.join("dotfiles/CLAUDE.md"), 0o600);
            ln(&h.join(".claude/CLAUDE.md"), h.join("dotfiles/CLAUDE.md"));
            put(&h.join(".claude-conta2/CLAUDE.md"), "# editado na conta");
            put(&h.join(".claude-conta2/settings.json"), r#"{"theme":"light"}"#);
            chmod(&h.join(".claude-conta2/settings.json"), 0o600);
        }, vec![cli(&PREP)]),
        // C95: a cópia da mudança para o compartilhado somente leitura falha: o arquivo da conta fica, e o resto sincroniza.
        "prep_shared_readonly_collision" => with_path(d2(sc(|h| {
            casa(h);
            conta(h, "conta2");
            chmod(&h.join(".claude/CLAUDE.md"), 0o444);
            put(&h.join(".claude-conta2/CLAUDE.md"), "# editado na conta");
        }, vec![cli(&PREP)]), 0, 0, NOT_SYNCED, ""), 0, 0, "<HOME>/.claude/CLAUDE.md"),
        // C123: objetos aninhados trocados inteiros pelos do principal.
        "settings_nested_objects_shallow" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            put(&h.join(".claude/settings.json"), r#"{"permissions": {"allow": ["Bash"]}, "hooks": {"Stop": [{"command": "a"}]}, "env": {"A": "1"}}"#);
            put(&h.join(".claude-conta2/settings.json"), r#"{"permissions": {"allow": ["Bash"], "deny": ["Edit"]}, "hooks": {"Stop": [{"command": "a"}], "Start": []}, "env": {"A": "1", "B": "2"}, "model": "opus"}"#);
        }, vec![cli(&PREP)]),
        // C139: dois servidores desfeitos, em ordem no aviso.
        "mcp_two_undone_sorted" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            put(&h.join(".claude.json"), r#"{"mcpServers": {"zeta": {"url": "z"}, "alpha": {"url": "a"}, "novo": {}}}"#);
            put(&h.join(".claude-conta2/.claude.json"), r#"{"mcpServers": {"zeta": {"url": "velho"}, "alpha": {"url": "velho"}}, "projects": {}}"#);
        }, vec![server(&PREP)]),
        // C140: a cópia sem a chave `mcpServers` a ganha no fim.
        "mcp_copy_without_key" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            put(&h.join(".claude-conta2/.claude.json"), r#"{"projects": {"/tmp/x": {}}, "numStartups": 2}"#);
        }, vec![server(&PREP)]),
        // Q08: escapes de controle nos valores, byte a byte.
        "settings_control_escapes" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            put(&h.join(".claude/settings.json"), "{\"ctl\": \"a\\bb\\fc\\rd\\ne\\u0000f\\u0001g\\u001bh\\u0085i\\u00a0j\\u2028k\\u2029l\", \"theme\": \"dark\"}");
            put(&h.join(".claude-conta2/settings.json"), r#"{"theme": "light"}"#);
        }, vec![cli(&PREP)]),
        // C59: avisos de todo tipo num `--prep` só; o MCP novo no `~/.claude.json` não avisa, que o terminal não espelha.
        "prep_every_warning_kind" => sc(|h| {
            casa(h);
            conta(h, "conta2");
            put(&h.join(".claude/settings.json"), r#"{"theme": "dark", "enabledPlugins": {"sumido@x": true}}"#);
            put(&h.join(".claude.json"), r#"{"mcpServers": {"tavily": {"url": "nova"}}}"#);
            put(&h.join(".claude-conta2/CLAUDE.md"), "# editado na conta");
            put(&h.join(".claude-conta2/settings.json"), r#"{"theme": "light"}"#);
            put(&h.join(".claude-conta2/projects/-tmp-x/memory/MEMORY.md"), "local");
        }, vec![cli(&PREP)]),
        // C155: entradas do registro de plugins em objeto, não em lista.
        "plugins_entries_object" => d3(sc(|h| { casa(h); conta(h, "conta2");
            shared_plugins(h, r#"{"a@x": true}"#, Some(r#"{"plugins": {"a@x": {"installPath": "/nada"}}}"#)); }, vec![cli(&PREP)]), 0),

        // ── cenários com o esperado no próprio teste ──
        "new_fixed_dirs" => Scenario { env: vec![("CP_CLAUDE_CONFIG_DIRS", "<HOME>/.claude")], ..sc(casa, vec![cli(&NEW)]) },
        "list_pending_dead_link" => sc(|h| { conta(h, "a"); conta(h, "b"); ln(&h.join(".claude-b/.hangar-account-pending"), h.join("nada")); },
            vec![cli(&["--list"])]),
        "prep_pending_dead_link" => sc(|h| { casa(h); conta(h, "conta2"); ln(&h.join(".claude-conta2/.hangar-account-pending"), h.join("nada")); },
            vec![cli(&PREP)]),
        other => panic!("cenário desconhecido: {other}"),
    }
}

macro_rules! scenarios {
    ($($name:ident),* $(,)?) => {
        const NAMES: &[&str] = &[$(stringify!($name)),*];
        $( #[test] fn $name() { check(stringify!($name)); } )*
    };
}

scenarios!(
    new_complete, new_existing_dir, new_broken_symlink, new_invalid_names, new_without_shared, new_symlink_refused,
    new_claude_json_truncated, new_claude_json_not_object, new_claude_json_unreadable, new_apelidos, new_without_claude_json,
    new_seed_format, list_rules, list_empty, help_flags, usage_errors, prep_fresh_idempotent, prep_project_new,
    prep_project_invalid, prep_settings_copy, prep_mirror_principal_wins, prep_plugin_from_account, prep_mcp_mirror,
    prep_mirror_warns_changed_key, prep_absent_key_kept, prep_settings_old_symlink, prep_dir_appears_later,
    prep_runtime_stays_local, prep_runtime_links_elsewhere, prep_dead_link_pruned, prep_local_change_goes_up,
    prep_local_identical, prep_drift_cap, prep_not_an_account, prep_file_vs_dir_drawer, prep_unexpected_symlink,
    prep_drift_symlink, prep_drift_is_file, prep_root_symlink, prep_memory_project_removed,
    prep_tmp_name_user_file, prep_drift_cap_per_origin, prep_plugins_warnings, prep_no_plugins_silent, prep_invalid_name,
    prep_name_32_chars, prep_pending_account, prep_marker_symlink_or_dir, prep_shared_missing, prep_shared_is_file,
    prep_guard_busy, prep_symlink_refused, prep_account_readonly, settings_principal_invalid, settings_copy_invalid,
    settings_not_object, settings_bom, settings_principal_missing_copy_invalid, settings_principal_missing,
    settings_principal_corrupt_seeded, settings_dead_old_link, settings_link_elsewhere, settings_copy_is_dir,
    settings_copy_unreadable, settings_loose_equality, settings_format, settings_duplicate_keys,
    settings_enabled_plugins_shapes, settings_lone_surrogate_equal, mcp_copy_missing, mcp_principal_invalid, mcp_not_object,
    mcp_principal_empty_or_not_dict, mcp_copy_not_dict, mcp_format, mcp_loose_equality, mcp_lone_surrogate, mcp_bom,
    plugins_registry_unreadable, plugins_registry_invalid, plugins_registry_not_object, plugins_entry_not_dict,
    plugins_install_path_number, plugins_install_path_shapes, plugins_enabled_shapes, plugins_list_truthy,
    plugins_list_falsy, plugins_seeded_not_object, shared_dead_link, user_dead_link_pruned, drift_slot_reuse,
    drift_unicode_digit, top_order,
    fifo_goes_to_drift, memory_local_project_is_file, shared_pending_marker, relative_link_kept,
    link_loop_drawer, never_link_names, prep_ignores_claude_config_dir,
    drift_prunes_link_entry, prep_absent_guard_busy, prep_shared_link_and_modes, prep_shared_readonly_collision,
    settings_nested_objects_shallow, mcp_two_undone_sorted, mcp_copy_without_key, settings_control_escapes,
    plugins_entries_object,
);

// ── execução ────────────────────────────────────────────────────────────────────────────────

struct Run { steps: Vec<Value>, tree: Value, diary: Vec<Value>, raw_diary: Vec<Value>, initial: Value }

static TMP: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"\.hangar-novo\.\d+\.[0-9a-f]{8}").unwrap());

fn norm(text: &str, home: &Path) -> String {
    let text = text.replace(home.to_str().unwrap(), "<HOME>");
    TMP.replace_all(&text, ".hangar-novo.<PID>.<HEX>").into_owned()
}

fn command(home: &Path, args: &[String], env: &[(&str, &str)]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hangar-server"));
    cmd.arg("conta");
    cmd.args(args).env_clear().current_dir(home).env("HOME", home).env("PATH", "/usr/bin:/bin")
        .env("LANG", "C.UTF-8").env("LC_ALL", "C.UTF-8");
    for (key, value) in env { cmd.env(key, value.replace("<HOME>", home.to_str().unwrap())); }
    // Umask fixo: o modo dos arquivos novos entra na comparação.
    unsafe { cmd.pre_exec(|| { libc::umask(0o022); Ok(()) }); }
    cmd
}

/// A guarda da conta presa em exclusivo por um `flock` à parte, até o comando terminar.
fn busy(home: &Path, account: &str) -> std::process::Child {
    let key = AccountKey::new(Provider::Claude, &home.join(format!(".claude-{account}"))).unwrap();
    let lock = hangar_server::accounts::AccountLocks::new(home.join(".hangar/account-locks")).path(&key).unwrap();
    mkdirs(lock.parent().unwrap());
    let child = Command::new("flock").arg("-x").arg(&lock).arg("sleep").arg("60").spawn().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while Command::new("flock").arg("-n").arg("-s").arg(&lock).arg("true").status().unwrap().success() {
        assert!(std::time::Instant::now() < deadline, "o flock não pegou a guarda");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    child
}

fn run(name: &str) -> Run { run_checked(name, &mut |_, _| {}) }

/// `run` com `seen` chamado a cada comando, antes do passo seguinte: a falha aponta o passo que divergiu.
fn run_checked(name: &str, seen: &mut dyn FnMut(usize, &Value)) -> Run {
    let scenario = scenario(name);
    let dir = tempfile::Builder::new().prefix("conta-rec-").tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    (scenario.build)(&home);
    let initial = tree(&home);
    let mut accounts = std::collections::BTreeSet::new();
    let mut steps = Vec::new();
    for step in &scenario.steps {
        let (args, held) = match step {
            Step::Fs(f) => { f(&home); continue; }
            Step::Server(args) => {
                accounts.insert(args[1].clone());
                steps.push(server_prep(&home, args));
                seen(steps.len() - 1, steps.last().unwrap());
                continue;
            }
            Step::Cli(args) => (args, None),
            Step::Busy(args) => (args, Some(busy(&home, &args[1]))),
        };
        if args.len() >= 2 && matches!(args[0].as_str(), "--prep" | "--new") { accounts.insert(args[1].clone()); }
        let out = command(&home, args, &scenario.env).output().unwrap_or_else(|e| panic!("{name}: não rodou: {e}"));
        if let Some(mut held) = held { held.kill().unwrap(); held.wait().unwrap(); }
        let stderr: Vec<String> = String::from_utf8_lossy(&out.stderr).lines().map(|l| norm(l, &home)).collect();
        steps.push(json!({"args": args.iter().map(|a| norm(a, &home)).collect::<Vec<_>>(), "exit": out.status.code(),
            "stdout": norm(&String::from_utf8_lossy(&out.stdout), &home), "stderr": stderr}));
        seen(steps.len() - 1, steps.last().unwrap());
    }
    let tree = tree(&home);
    let (diary, raw_diary) = diary(&home, &accounts);
    unlock(&home);
    Run { steps, tree, diary, raw_diary, initial }
}

/// `--prep <conta> [<projeto>]` como o servidor reconcilia: no próprio processo, com o `~/.claude.json` como
/// fonte do espelho, e a saída e o diário no formato do comando.
fn server_prep(home: &Path, args: &[String]) -> Value {
    umask_022();
    let [flag, name, project @ ..] = args else { panic!("passo do servidor sem conta: {args:?}") };
    assert_eq!(flag, "--prep");
    let outcome = claude_config::reconcile_account(home, Some(home.join(".claude.json").as_path()), name,
        project.first().map(String::as_str), EACH);
    claude_config::write_cli_diary(&env_of(home), &outcome.diary);
    let (exit, stdout, stderr): (i32, String, Vec<String>) = match outcome.result {
        Ok(warnings) => (0, format!("{}\n", home.join(format!(".claude-{name}")).display()),
            warnings.iter().map(|w| format!("hangar-conta: {w}")).collect()),
        Err(error) => (if matches!(error, ConfigError::Refused(_)) { 1 } else { 126 }, String::new(),
            vec![format!("hangar-conta: {}", error.cause())]),
    };
    json!({"args": args.iter().map(|a| norm(a, home)).collect::<Vec<_>>(), "exit": exit, "stdout": norm(&stdout, home),
        "stderr": stderr.iter().map(|l| norm(l, home)).collect::<Vec<_>>()})
}

/// O estado de cada caminho do HOME, menos `~/.hangar` (diário e guardas): tipo, alvo do link, bytes e
/// modo do arquivo. mtime fica fora.
fn tree(home: &Path) -> Value {
    fn walk(home: &Path, dir: &Path, out: &mut BTreeMap<String, Value>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path == home.join(".hangar") { continue; }
            let key = norm(&path.to_string_lossy(), home);
            let meta = std::fs::symlink_metadata(&path).unwrap();
            let value = if meta.file_type().is_symlink() {
                json!({"kind": "symlink", "target": norm(&std::fs::read_link(&path).unwrap().to_string_lossy(), home)})
            } else if meta.is_dir() {
                walk(home, &path, out);
                if std::fs::read_dir(&path).is_ok() { json!({"kind": "dir"}) } else { json!({"kind": "dir", "unreadable": true}) }
            } else if meta.is_file() {
                let mode = format!("{:04o}", meta.permissions().mode() & 0o7777);
                match std::fs::read(&path) {
                    Ok(bytes) => match String::from_utf8(bytes) {
                        Ok(text) => json!({"kind": "file", "mode": mode, "text": norm(&text, home)}),
                        Err(e) => json!({"kind": "file", "mode": mode, "hex": e.as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>()}),
                    },
                    Err(_) => json!({"kind": "file", "mode": mode, "unreadable": true}),
                }
            } else {
                json!({"kind": "other"})
            };
            out.insert(key, value);
        }
    }
    let mut out = BTreeMap::new();
    walk(home, home, &mut out);
    serde_json::to_value(out).unwrap()
}

/// Devolve as permissões que os cenários tiraram, para a pasta temporária sair inteira.
fn unlock(home: &Path) {
    for entry in walkdir(home) {
        let Ok(meta) = std::fs::symlink_metadata(&entry) else { continue };
        if meta.file_type().is_symlink() { continue; }
        let _ = std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(if meta.is_dir() { 0o755 } else { 0o644 }));
    }
}
fn walkdir(root: &Path) -> Vec<PathBuf> {
    let _ = std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o755));
    let mut out = vec![root.to_owned()];
    let mut i = 0;
    while i < out.len() {
        let dir = out[i].clone();
        i += 1;
        if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755));
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() { out.push(entry.path()); }
        }
    }
    out
}

fn account_id(home: &Path, account: &str) -> String {
    let path = home.join(format!(".claude-{account}"));
    let digest = ring::digest::digest(&ring::digest::SHA256, path.to_str().unwrap().as_bytes());
    digest.as_ref().iter().map(|b| format!("{b:02x}")).collect::<String>()[..16].to_owned()
}

/// Os eventos `conta.reconciliar.*` de todo `uso-*.jsonl` sob o diário, com os campos do contrato.
fn diary(home: &Path, accounts: &std::collections::BTreeSet<String>) -> (Vec<Value>, Vec<Value>) {
    let mut files: Vec<PathBuf> = walkdir(&home.join(".hangar/logs/diario")).into_iter()
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("uso-") && n.ends_with(".jsonl"))).collect();
    files.sort();
    let ids: BTreeMap<String, String> = accounts.iter().map(|a| (account_id(home, a), "<CONTA_ID>".to_owned())).collect();
    let (mut kept, mut raw) = (vec![], vec![]);
    for file in files {
        for line in std::fs::read_to_string(&file).unwrap().lines().filter(|l| !l.trim().is_empty()) {
            let event: Value = serde_json::from_str(line).unwrap();
            if !event["evento"].as_str().is_some_and(|e| e.starts_with("conta.reconciliar")) { continue; }
            let mut fields = Map::new();
            for key in ["evento", "nivel", "provider", "etapa", "conta_id", "codigo", "quantidade"] {
                if let Some(value) = event.get(key) {
                    let value = match (key, value.as_str()) {
                        ("conta_id", Some(id)) => json!(ids.get(id).cloned().unwrap_or_else(|| id.to_owned())),
                        _ => value.clone(),
                    };
                    fields.insert(key.into(), value);
                }
            }
            kept.push(Value::Object(fields));
            raw.push(event);
        }
    }
    (kept, raw)
}

/// Toda linha da tabela é de um cenário testado; sem isto, linha órfã nunca rodaria.
#[test]
fn every_table_row_has_a_scenario() {
    const MEMORY: [&str; 3] = ["memory_cases", "prep_memory_local_drawer", "prep_every_warning_kind"];
    let rows: Vec<Value> = serde_json::from_str(cases::CASES).unwrap();
    let names: std::collections::BTreeSet<&str> = rows.iter().map(|row| row["name"].as_str().unwrap()).collect();
    let tested: std::collections::BTreeSet<&str> = NAMES.iter().chain(&MEMORY).copied().collect();
    assert_eq!(names, tested);
}

// ── comparação ──────────────────────────────────────────────────────────────────────────────

/// O cenário por extenso: `BASE_TREE` mais a diferença dele, e os eventos do diário pela posição.
fn fixture(name: &str) -> Value {
    static TABLE: std::sync::LazyLock<BTreeMap<String, Value>> = std::sync::LazyLock::new(|| {
        let base: Map<String, Value> = serde_json::from_str(cases::BASE_TREE).unwrap();
        let events: Vec<Value> = serde_json::from_str(cases::EVENTS).unwrap();
        let rows: Vec<Value> = serde_json::from_str(cases::CASES).unwrap();
        assert_eq!(rows.len(), 112);
        rows.into_iter().map(|row| {
            let mut tree = base.clone();
            for (key, value) in row["tree"].as_object().unwrap() {
                if value.is_null() { tree.remove(key); } else { tree.insert(key.clone(), value.clone()); }
            }
            let diary: Vec<Value> = row["diary"].as_array().unwrap().iter().map(|i| events[i.as_u64().unwrap() as usize].clone()).collect();
            (row["name"].as_str().unwrap().to_owned(), json!({"steps": row["steps"], "tree": tree, "diary": diary}))
        }).collect()
    });
    TABLE.get(name).unwrap_or_else(|| panic!("cenário sem esperado na tabela: {name}")).clone()
}

/// D6: as vagas da memória, com o nome antigo (`memory.N`) ou o de agora (`memory-<projeto>.N`, U10),
/// renumeradas pela ordem do conteúdo, igual nos dois lados.
fn d6_tree(tree: &Value) -> Value {
    let map = tree.as_object().unwrap();
    let slot = regex::Regex::new(r"^(<HOME>/[^/]+/\.drift/memory)((?:-[^/.]*)?\.\d+)(/.*)?$").unwrap();
    let mut groups: BTreeMap<String, BTreeMap<String, Value>> = BTreeMap::new();
    for (key, value) in map {
        if let Some(c) = slot.captures(key) {
            groups.entry(c[2].to_owned()).or_default().insert(c.get(3).map_or("", |m| m.as_str()).to_owned(), value.clone());
        }
    }
    let mut order: Vec<(String, String)> = groups.iter().map(|(n, g)| (serde_json::to_string(g).unwrap(), n.clone())).collect();
    order.sort();
    let rank: BTreeMap<String, usize> = order.iter().enumerate().map(|(i, (_, n))| (n.clone(), i + 1)).collect();
    let mut out = Map::new();
    for (key, value) in map {
        let key = match slot.captures(key) {
            Some(c) => format!("{}.{}{}", &c[1], rank[&c[2]], c.get(3).map_or("", |m| m.as_str())),
            None => key.clone(),
        };
        out.insert(key, value.clone());
    }
    Value::Object(out)
}

fn compare_step(name: &str, i: usize, want: &Value, got: &Value, rules: &Rules) {
    assert_eq!(want["args"], got["args"], "{name}[{i}]");
    assert_eq!(want["exit"], got["exit"], "{name}[{i}] {}: código de saída; stderr {}", want["args"], got["stderr"]);
    assert_eq!(want["stdout"], got["stdout"], "{name}[{i}] {}: stdout", want["args"]);
    let mut want_err: Vec<String> = serde_json::from_value(want["stderr"].clone()).unwrap();
    let mut got_err: Vec<String> = serde_json::from_value(got["stderr"].clone()).unwrap();
    if rules.d3.contains(&i) {
        assert!(got_err.len() == 1 && got_err[0].starts_with("hangar-conta: ") && !got_err[0].starts_with(FAILED),
            "{name}[{i}] D3: uma linha `hangar-conta:`: {got_err:?}");
        return;
    }
    for (step, line, prefix, suffix) in &rules.d2 {
        if *step != i { continue; }
        for (side, lines) in [("esperado", &mut want_err), ("recebido", &mut got_err)] {
            let text = lines.get(*line).unwrap_or_else(|| panic!("{name}[{i}] D2: {side} sem a linha {line}: {lines:?}"));
            assert!(text.starts_with(prefix) && text.ends_with(suffix) && text.len() > prefix.len() + suffix.len(),
                "{name}[{i}] D2: {side} fora do texto fixo {prefix:?}…{suffix:?}: {text:?}");
            let detail = &text[prefix.len()..text.len() - suffix.len()];
            for (_, _, path) in rules.path.iter().filter(|(s, l, _)| *s == i && l == line) {
                assert!(detail.contains(path), "{name}[{i}] {side}: o erro do sistema perdeu o caminho {path:?}: {detail:?}");
            }
            lines[*line] = format!("{prefix}<ERRO>{suffix}");
        }
    }
    if rules.d6 {
        want_err.sort();
        got_err.sort();
    }
    assert_eq!(want_err, got_err, "{name}[{i}] {}: stderr", want["args"]);
}

fn check(name: &str) {
    let expected = fixture(name);
    let rules = scenario(name).rules;
    let want_steps = expected["steps"].as_array().unwrap();
    let got = run_checked(name, &mut |i, got| {
        let want = want_steps.get(i).unwrap_or_else(|| panic!("{name}: passo {i} a mais"));
        compare_step(name, i, want, got, &rules);
    });
    assert_eq!(want_steps.len(), got.steps.len(), "{name}: passos");
    let (want_tree, got_tree) = if rules.d6 { (d6_tree(&expected["tree"]), d6_tree(&got.tree)) } else { (expected["tree"].clone(), got.tree.clone()) };
    assert_tree(name, &want_tree, &got_tree);
    assert_eq!(expected["diary"], json!(got.diary), "{name}: diário");
    one_operation_per_run(name, &got.raw_diary);
}

fn assert_tree(name: &str, want: &Value, got: &Value) {
    let (want, got) = (want.as_object().unwrap(), got.as_object().unwrap());
    let mut diff = vec![];
    for key in want.keys().chain(got.keys()).collect::<std::collections::BTreeSet<_>>() {
        if want.get(key) != got.get(key) { diff.push(format!("{key}: esperado {:?} / recebido {:?}", want.get(key), got.get(key))); }
    }
    assert!(diff.is_empty(), "{name}: árvore difere\n{}", diff.join("\n"));
}

/// Todos os eventos de uma reconciliação levam a mesma `operacao`, e o `.fim` leva `ms`.
fn one_operation_per_run(name: &str, events: &[Value]) {
    let mut current: Option<&str> = None;
    for event in events {
        let evento = event["evento"].as_str().unwrap();
        let op = event["operacao"].as_str().unwrap_or_else(|| panic!("{name}: {evento} sem operacao"));
        if evento == "conta.reconciliar.inicio" { current = Some(op); continue; }
        assert_eq!(Some(op), current, "{name}: {evento} fora da operação do início");
        if evento == "conta.reconciliar.fim" {
            assert!(event["ms"].is_u64(), "{name}: .fim sem ms");
            current = None;
        }
    }
}

// ── esperado no próprio teste ───────────────────────────────────────────────────────────────

/// D12: com `CP_CLAUDE_CONFIG_DIRS` setado a criação recusa como a do app.
#[test]
fn new_fixed_dirs() {
    let got = run("new_fixed_dirs");
    assert_eq!(got.steps[0]["exit"], 1);
    assert_eq!(got.steps[0]["stderr"], json!(["hangar-conta: CP_CLAUDE_CONFIG_DIRS está setado: a lista de contas é fixa por ambiente. \
        Remova a variável ou acrescente a conta nela."]));
    assert_eq!(got.steps[0]["stdout"], "");
    assert_tree("new_fixed_dirs", &got.initial, &got.tree);
}

/// D13: pendência que é link morto também tira a pasta da lista (a abertura do Rust já fazia assim).
#[test]
fn list_pending_dead_link() {
    let got = run("list_pending_dead_link");
    assert_eq!((got.steps[0]["exit"].clone(), got.steps[0]["stdout"].clone()), (json!(0), json!("a\n")));
}

/// D13: e a reconciliação recusa como conta inexistente, sem mexer em nada.
#[test]
fn prep_pending_dead_link() {
    let got = run("prep_pending_dead_link");
    assert_eq!(got.steps[0]["exit"], 1);
    assert_eq!(got.steps[0]["stderr"], json!(["hangar-conta: <HOME>/.claude-conta2 não é uma conta criada pelo hangar"]));
    assert_tree("prep_pending_dead_link", &got.initial, &got.tree);
    assert!(got.diary.is_empty());
}

/// B1 (U3): `.claude.json.lock` e `mcp-needs-auth-cache.json` são runtime da conta: os dois ficam nela,
/// sem ir para a gaveta nem subir para o `~/.claude`.
#[test]
fn b1_runtime_not_listed() {
    let got = run("b1_runtime_not_listed");
    assert_eq!((got.steps[0]["exit"].clone(), got.steps[0]["stderr"].clone()), (json!(0), json!([])));
    let tree = got.tree.as_object().unwrap();
    assert_eq!(tree["<HOME>/.claude-conta2/.claude.json.lock"], json!({"kind": "dir"}));
    assert_eq!(tree["<HOME>/.claude-conta2/mcp-needs-auth-cache.json"]["text"], r#"{"conta": 1}"#);
    assert_eq!(tree["<HOME>/.claude/mcp-needs-auth-cache.json"]["text"], "{}", "o cache da conta não sobe");
    assert!(!tree.contains_key("<HOME>/.claude-conta2/.drift"));
}

/// B2 (U3): a entrada que acabou de entrar na gaveta nunca é podada, mesmo mais velha que as irmãs;
/// ficam ela e as mais novas, e o aviso "movido pra .drift/…" diz a verdade.
#[test]
fn drift_just_moved_pruned() {
    let got = run("drift_just_moved_pruned");
    assert_eq!(got.steps[0]["stderr"], json!(["hangar-conta: 'hooks' era local nesta conta; movido pra .drift/hooks.4"]));
    let tree = got.tree.as_object().unwrap();
    assert_eq!(tree.get("<HOME>/.claude-conta2/.drift/hooks.4").map(|e| e["text"].clone()), Some(json!("velho")),
        "a recém-movida foi podada");
    let kept = tree.keys().filter(|k| k.starts_with("<HOME>/.claude-conta2/.drift/hooks.")).count();
    assert_eq!(kept, 3, "teto de três por nome de origem");
}

/// U10: a memória local de cada projeto vai para a gaveta com o nome dele (`memory-<projeto>`); a tabela
/// a tem pelo nome único `memory`. As vagas da memória são comparadas pelo conteúdo, e cada aviso de
/// memória recebido tem de citar o mesmo nome no rótulo e na vaga; `projects` são os projetos que foram
/// para a gaveta.
fn check_memory_after(name: &str, projects: &[&str]) {
    let expected = fixture(name);
    let got = run(name);
    let warning = regex::Regex::new(r"^hangar-conta: '(memory[^']*)' era local nesta conta; movido pra \.drift/(memory[^ ]*)\.\d+$").unwrap();
    let mut moved = std::collections::BTreeSet::new();
    let want_steps = expected["steps"].as_array().unwrap();
    assert_eq!(want_steps.len(), got.steps.len(), "{name}: passos");
    for (i, (want, got)) in want_steps.iter().zip(&got.steps).enumerate() {
        assert_eq!((&want["args"], &want["exit"], &want["stdout"]), (&got["args"], &got["exit"], &got["stdout"]), "{name}[{i}]");
        let mut canon = |lines: &Value, received: bool| -> Vec<String> {
            lines.as_array().unwrap().iter().map(|line| {
                let line = line.as_str().unwrap();
                let Some(c) = warning.captures(line) else { return line.to_owned() };
                assert_eq!(&c[1], &c[2], "{name}[{i}]: rótulo e vaga diferentes: {line}");
                if received {
                    let project = c[1].strip_prefix("memory-").unwrap_or_else(|| panic!("{name}[{i}]: sem o projeto: {line}"));
                    moved.insert(project.to_owned());
                } else {
                    assert_eq!(&c[1], "memory", "{name}[{i}]: a tabela tem o nome só de memory");
                }
                "<memória para a gaveta>".to_owned()
            }).collect()
        };
        assert_eq!(canon(&want["stderr"], false), canon(&got["stderr"], true), "{name}[{i}]: stderr");
    }
    assert_eq!(moved, projects.iter().map(|p| p.to_string()).collect(), "{name}: projetos que foram para a gaveta");
    for project in projects {
        assert!(got.tree.as_object().unwrap().keys().any(|k| k.starts_with(&format!("<HOME>/.claude-conta2/.drift/memory-{project}."))),
            "{name}: a gaveta não tem memory-{project}");
    }
    assert_tree(name, &d6_tree(&expected["tree"]), &d6_tree(&got.tree));
    assert_eq!(expected["diary"], json!(got.diary), "{name}: diário");
}

#[test]
fn memory_cases() { check_memory_after("memory_cases", &["-arquivo", "-link-errado"]); }

#[test]
fn prep_memory_local_drawer() { check_memory_after("prep_memory_local_drawer", &["-tmp-x"]); }

#[test]
fn prep_every_warning_kind() { check_memory_after("prep_every_warning_kind", &["-tmp-x"]); }

/// U10/B3: com um nome de gaveta por projeto, o teto conta por projeto: o quarto projeto não leva a
/// memória de outro.
#[test]
fn b3_memory_shared_bucket() {
    let slots = |tree: &Value| tree.as_object().unwrap().keys()
        .filter(|k| k.starts_with("<HOME>/.claude-conta2/.drift/memory") && !k.contains("/MEMORY.md")).count();
    let got = run("b3_memory_shared_bucket");
    let mut stderr: Vec<String> = serde_json::from_value(got.steps[0]["stderr"].clone()).unwrap();
    stderr.sort();
    let projects = ["-p1", "-p2", "-p3", "-p4"];
    assert_eq!(stderr, projects.map(|p| format!("hangar-conta: 'memory-{p}' era local nesta conta; movido pra .drift/memory-{p}.1")));
    assert_eq!(slots(&got.tree), 4, "cada projeto guarda a sua");
    for p in projects {
        assert_eq!(got.tree[format!("<HOME>/.claude-conta2/.drift/memory-{p}.1/MEMORY.md")]["text"], format!("local {p}"));
    }
}

/// O nome da gaveta da memória cabe no limite de 255 bytes de um nome de arquivo mesmo com o nome de
/// projeto longo que a pasta aceita, e continua um por projeto e o mesmo a cada passada.
#[test]
fn a_long_project_name_still_fits_the_memory_drawer() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    conta(&home, "conta2");
    let (long_a, long_b) = (format!("-{}", "a".repeat(249)), format!("-{}b", "a".repeat(248)));
    let local = |p: &str| home.join(format!(".claude-conta2/projects/{p}/memory"));
    for p in [&long_a, &long_b] {
        put(&home.join(format!(".claude/projects/{p}/memory/MEMORY.md")), "comum");
        put(&local(p).join("MEMORY.md"), format!("local {p}"));
    }
    let warning = regex::Regex::new(r"^hangar-conta: '([^']+)' era local nesta conta; movido pra \.drift/([^ ]+)\.(\d+)$").unwrap();
    let prep = || -> Vec<(String, String)> {
        let out = command(&home, &PREP.map(str::to_owned), &[]).output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{stderr}");
        stderr.lines().filter_map(|l| warning.captures(l)).map(|c| {
            assert_eq!(&c[1], &c[2], "rótulo e vaga diferentes");
            (c[1].to_owned(), c[3].to_owned())
        }).collect()
    };
    let first = prep();
    assert_eq!(first.len(), 2, "{first:?}");
    assert_ne!(first[0].0, first[1].0, "dois projetos longos com o mesmo começo dividem a gaveta");
    for (name, slot) in &first {
        assert!(name.starts_with("memory-") && format!("{name}.{slot}").len() <= 255, "{name}");
        assert!(home.join(format!(".claude-conta2/.drift/{name}.{slot}/MEMORY.md")).is_file());
    }
    rm(&local(&long_a));
    put(&local(&long_a).join("MEMORY.md"), "de novo");
    let second = prep();
    let name_a = &first.iter().find(|(n, _)| home.join(format!(".claude-conta2/.drift/{n}.1/MEMORY.md")).is_file()
        && std::fs::read_to_string(home.join(format!(".claude-conta2/.drift/{n}.1/MEMORY.md"))).unwrap() == format!("local {long_a}")).unwrap().0;
    assert_eq!(second, vec![(name_a.clone(), "2".to_owned())], "o nome não é o mesmo a cada passada");
}

/// Um item que não sincroniza é o único que fica de fora, com o motivo; consertado, a passada seguinte o traz.
#[test]
fn what_cannot_be_synced_is_a_warning_and_the_rest_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    conta(&home, "conta2");
    let account = home.join(".claude-conta2");
    put(&home.join(".claude/settings.json"), "{bad");
    put(&home.join(".claude/projects/-tmp-y/memory/MEMORY.md"), "m");
    put(&account.join("projects/-tmp-x"), "arquivo no lugar da pasta");
    put(&account.join(".drift"), "arquivo no lugar da gaveta");
    mkdirs(&account.join("skills"));
    let prep = || claude_config::reconcile_account(&home, Some(home.join(".claude.json").as_path()), "conta2", Some("-novo"), EACH).result.unwrap();
    let links_to = |path: &str, target: &str| std::fs::read_link(account.join(path)).is_ok_and(|t| t == home.join(target));

    let warnings = prep();
    assert_eq!(warnings.len(), 3, "um aviso por item: {warnings:?}");
    for part in [".drift", "settings.json principal", "projects/-tmp-x"] {
        assert!(warnings.iter().any(|w| w.contains(part)), "falta o aviso de {part}: {warnings:?}");
    }
    assert!(links_to("CLAUDE.md", ".claude/CLAUDE.md"));
    assert!(links_to("projects/-tmp-y/memory", ".claude/projects/-tmp-y/memory") && links_to("projects/-novo/memory", ".claude/projects/-novo/memory"));
    assert!(account.join("skills").is_dir() && !links_to("skills", ".claude/skills"), "o que não saiu para a gaveta fica no lugar");
    assert!(!account.join("settings.json").exists(), "o principal quebrado não vira a cópia da conta");

    put(&home.join(".claude/settings.json"), r#"{"theme":"dark"}"#);
    rm(&account.join("projects/-tmp-x"));
    rm(&account.join(".drift"));
    let warnings = prep();
    assert!(warnings.len() == 1 && warnings[0].contains("movido pra .drift/skills.1"), "{warnings:?}");
    assert!(links_to("skills", ".claude/skills") && links_to("projects/-tmp-x/memory", ".claude/projects/-tmp-x/memory"));
    assert_eq!(std::fs::read_to_string(account.join("settings.json")).unwrap(), r#"{"theme":"dark"}"#);
}

/// Com o `~/.claude` fora do ar todo atalho da conta parece morto: nenhum é apagado.
#[test]
fn a_missing_shared_folder_leaves_the_account_links_alone() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    conta(&home, "conta2");
    let account = home.join(".claude-conta2");
    let prep = || claude_config::reconcile_account(&home, Some(home.join(".claude.json").as_path()), "conta2", None, EACH).result.unwrap();
    assert_eq!(prep(), Vec::<String>::new());
    std::fs::rename(home.join(".claude"), home.join("fora-do-ar")).unwrap();
    assert_eq!(prep().len(), 1);
    assert!(std::fs::symlink_metadata(account.join("skills")).unwrap().file_type().is_symlink());
    assert!(!home.join(".claude").exists(), "a pasta principal não é recriada vazia");
}

/// U9(a): a vaga da gaveta ocupada por link morto conta como ocupada. Por livre, a pasta não entrava (toda
/// abertura da conta falhava) e o arquivo sobrescrevia o link sem aviso.
#[test]
fn drift_slot_dead_link_dir() {
    let got = run("drift_slot_dead_link_dir");
    assert_eq!((got.steps[0]["exit"].clone(), got.steps[0]["stderr"].clone()),
        (json!(0), json!(["hangar-conta: 'skills' era local nesta conta; movido pra .drift/skills.2"])));
    let tree = got.tree.as_object().unwrap();
    assert_eq!(tree["<HOME>/.claude-conta2/.drift/skills.1"], json!({"kind": "symlink", "target": "<HOME>/nada"}), "o link morto fica");
    assert_eq!(tree["<HOME>/.claude-conta2/.drift/skills.2/a.md"]["text"], "meu");
    assert_eq!(tree["<HOME>/.claude-conta2/skills"], json!({"kind": "symlink", "target": "<HOME>/.claude/skills"}));
}

#[test]
fn drift_slot_dead_link_file() {
    let got = run("drift_slot_dead_link_file");
    assert_eq!((got.steps[0]["exit"].clone(), got.steps[0]["stderr"].clone()),
        (json!(0), json!(["hangar-conta: 'hooks' era local nesta conta; movido pra .drift/hooks.2"])));
    let tree = got.tree.as_object().unwrap();
    assert_eq!(tree["<HOME>/.claude-conta2/.drift/hooks.1"], json!({"kind": "symlink", "target": "<HOME>/nada"}), "o link morto fica");
    assert_eq!(tree["<HOME>/.claude-conta2/.drift/hooks.2"]["text"], "meu");
    assert_eq!(tree["<HOME>/.claude-conta2/hooks"], json!({"kind": "symlink", "target": "<HOME>/.claude/hooks"}));
}

/// B1: o link antigo desses dois para o `~/.claude` é desfeito, como o dos outros arquivos de runtime.
#[test]
fn b1_runtime_links_into_the_shared_folder_are_undone() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    conta(&home, "conta2");
    mkdirs(&home.join(".claude/.claude.json.lock"));
    put(&home.join(".claude/mcp-needs-auth-cache.json"), "{}");
    let account = home.join(".claude-conta2");
    mkdirs(&home.join(".claude/.oauth_refresh.lock"));
    put(&home.join(".claude/.oauth_refresh.lock.owner"), "1");
    ln(&account.join(".claude.json.lock"), home.join(".claude/.claude.json.lock"));
    ln(&account.join("mcp-needs-auth-cache.json"), home.join(".claude/mcp-needs-auth-cache.json"));
    ln(&account.join(".oauth_refresh.lock"), home.join(".claude/.oauth_refresh.lock"));
    ln(&account.join(".oauth_refresh.lock.owner"), home.join(".claude/.oauth_refresh.lock.owner"));
    assert_eq!(claude_config::reconcile(&home, Some(home.join(".claude.json").as_path()), &account, None).result.unwrap(), Vec::<String>::new());
    for name in [".claude.json.lock", "mcp-needs-auth-cache.json", ".oauth_refresh.lock", ".oauth_refresh.lock.owner"] {
        assert!(std::fs::symlink_metadata(account.join(name)).is_err(), "{name} seguiu ligado ao ~/.claude");
    }
    assert!(!account.join(".drift").exists());
}

/// A trava com que o CLI renova o token, uma renovação por vez, é da conta: nem vai para a gaveta nem sobe
/// para o `~/.claude`.
#[test]
fn oauth_refresh_lock_stays_in_each_account() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    conta(&home, "conta2");
    mkdirs(&home.join(".claude/.oauth_refresh.lock"));
    put(&home.join(".claude/.oauth_refresh.lock.owner"), "principal");
    let account = home.join(".claude-conta2");
    mkdirs(&account.join(".oauth_refresh.lock"));
    put(&account.join(".oauth_refresh.lock.owner"), "conta2");
    assert_eq!(claude_config::reconcile(&home, Some(home.join(".claude.json").as_path()), &account, None).result.unwrap(), Vec::<String>::new());
    assert!(std::fs::symlink_metadata(account.join(".oauth_refresh.lock")).unwrap().is_dir(), "a trava da conta seguiu nela");
    assert_eq!(std::fs::read_to_string(account.join(".oauth_refresh.lock.owner")).unwrap(), "conta2");
    assert_eq!(std::fs::read_to_string(home.join(".claude/.oauth_refresh.lock.owner")).unwrap(), "principal", "o dono da trava da conta não sobe");
    assert!(!account.join(".drift").exists());
}

// ── o núcleo pela biblioteca ────────────────────────────────────────────────────────────────

use hangar_server::accounts::claude_config::{self, ConfigError};
use hangar_server::accounts::environment::AccountEnvironment;

fn env_of(home: &Path) -> AccountEnvironment {
    AccountEnvironment::from_map([("HOME".to_owned(), home.to_string_lossy().into_owned())].into())
}

/// T33: duas contas com versões diferentes do mesmo arquivo ao mesmo tempo. A trava compartilhada
/// serializa: o `~/.claude` fica com uma das versões inteira, as duas religadas e as duas avisam.
#[test]
fn two_accounts_reconciling_together_keep_one_whole_version() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    let versions = [("conta_a", "# regras da a"), ("conta_b", "# regras da b")];
    for (name, text) in versions {
        conta(&home, name);
        put(&home.join(format!(".claude-{name}/CLAUDE.md")), text);
    }
    // Com a trava das contas presa por outro dono, a conta_b espera sem tocar no `~/.claude`.
    let holder = std::fs::OpenOptions::new().read(true).append(true).create(true).open(home.join(".hangar-contas.lock")).unwrap();
    holder.lock().unwrap();
    std::thread::scope(|s| {
        let waiting = s.spawn(|| claude_config::reconcile_account(&home, Some(home.join(".claude.json").as_path()), "conta_b", None, EACH).result);
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(std::fs::read_to_string(home.join(".claude/CLAUDE.md")).unwrap(), "# regras", "a conta_b subiu o arquivo sem a trava");
        assert!(!std::fs::symlink_metadata(home.join(".claude-conta_b/CLAUDE.md")).unwrap().file_type().is_symlink());
        holder.unlock().unwrap();
        assert!(waiting.join().unwrap().is_ok());
    });
    put(&home.join(".claude/CLAUDE.md"), "# regras");
    let link = home.join(".claude-conta_b/CLAUDE.md");
    std::fs::remove_file(&link).unwrap();
    put(&link, "# regras da b");
    let barrier = std::sync::Barrier::new(2);
    let warnings: Vec<Vec<String>> = std::thread::scope(|s| {
        let runs: Vec<_> = versions.iter().map(|(name, _)| s.spawn(|| {
            barrier.wait();
            claude_config::reconcile_account(&home, Some(home.join(".claude.json").as_path()), name, None, EACH).result.unwrap()
        })).collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    let shared = std::fs::read_to_string(home.join(".claude/CLAUDE.md")).unwrap();
    assert!(versions.iter().any(|(_, text)| *text == shared), "{shared:?}");
    for (name, _) in versions {
        assert!(std::fs::symlink_metadata(home.join(format!(".claude-{name}/CLAUDE.md"))).unwrap().file_type().is_symlink());
    }
    for list in warnings { assert!(list.iter().any(|w| w.contains("CLAUDE.md")), "{list:?}"); }
}

/// T54: o `conta --prep` segura a guarda compartilhada da conta enquanto reconcilia. Com a trava das
/// contas presa por fora ele espera dentro da reconciliação, e a exclusão da conta (exclusiva) não passa.
#[test]
fn the_prep_command_holds_the_account_guard_while_reconciling() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    conta(&home, "conta2");
    let holder = std::fs::OpenOptions::new().read(true).append(true).create(true).open(home.join(".hangar-contas.lock")).unwrap();
    holder.lock().unwrap();
    let mut child = command(&home, &PREP.map(str::to_owned), &[])
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let key = AccountKey::new(Provider::Claude, &home.join(".claude-conta2")).unwrap();
    let locks = hangar_server::accounts::AccountLocks::new(home.join(".hangar/account-locks"));
    let exclusive = || locks.try_acquire(&key, hangar_server::accounts::GuardMode::Exclusive).is_ok();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let held = loop {
        if !exclusive() { break true; }
        if std::time::Instant::now() > deadline { break false; }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let still_waiting = child.try_wait().unwrap().is_none();
    holder.unlock().unwrap();
    let status = child.wait().unwrap();
    assert!(held, "a guarda da conta estava livre durante a reconciliação");
    assert!(still_waiting, "o comando terminou sem esperar a trava das contas");
    assert!(status.success());
    assert!(exclusive(), "a guarda ficou presa depois do comando");
}

/// A mesma conta reconciliada duas vezes ao mesmo tempo: as travas serializam (sem elas, as duas mandam
/// a mesma pasta local para a gaveta e a segunda falha no meio) e as duas terminam sem erro.
#[test]
fn the_same_account_reconciling_twice_at_once_never_fails() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    conta(&home, "conta2");
    for i in 0..30 {
        // Uma pasta local no lugar do link: as duas querem tirá-la para a gaveta ao mesmo tempo.
        let skills = home.join(".claude-conta2/skills");
        if std::fs::symlink_metadata(&skills).is_ok() { rm(&skills); }
        put(&skills.join("v.md"), i.to_string());
        let barrier = std::sync::Barrier::new(2);
        let results: Vec<_> = std::thread::scope(|s| {
            let runs: Vec<_> = (0..2).map(|_| s.spawn(|| {
                barrier.wait();
                claude_config::reconcile_account(&home, Some(home.join(".claude.json").as_path()), "conta2", Some("-p"), EACH).result
            })).collect();
            runs.into_iter().map(|r| r.join().unwrap()).collect()
        });
        for result in results { assert!(result.is_ok(), "{result:?}"); }
    }
    assert_eq!(std::fs::read_link(home.join(".claude-conta2/skills")).unwrap(), home.join(".claude/skills"));
}

/// M3: trava presa por outro dono recusa no teto, com o caminho dela, sem entrar na reconciliação.
#[test]
fn a_held_configuration_lock_refuses_at_the_deadline() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    conta(&home, "conta2");
    let account = home.join(".claude-conta2");
    for (path, create) in [(home.join(".hangar-contas.lock"), true), (account.join(".hangar-conta"), false)] {
        let holder = std::fs::OpenOptions::new().read(true).write(true).create(create).truncate(false).open(&path).unwrap();
        holder.lock().unwrap();
        let started = std::time::Instant::now();
        let outcome = claude_config::reconcile_locked(&home, Some(home.join(".claude.json").as_path()), &account, None, ".hangar-conta",
            claude_config::Wait::Each(std::time::Duration::from_millis(300)));
        let waited = started.elapsed();
        match outcome.result {
            Err(ConfigError::Refused(detail)) => assert_eq!(detail,
                format!("a trava {} ficou presa por outro processo por mais de 0 s", path.display())),
            other => panic!("{}: esperava a recusa no teto: {other:?}", path.display()),
        }
        assert!(waited >= std::time::Duration::from_millis(300), "desistiu antes do teto: {waited:?}");
        assert!(outcome.diary.is_empty(), "nada da reconciliação rodou");
        assert!(!account.join("skills").exists());
        holder.unlock().unwrap();
    }
}

/// Conta com MCP a espelhar e a trava do Claude Code no `.claude.json` dela largada (vencida): o espelho
/// grava sem ela, como o Claude Code faz.
fn stale_config_lock(home: &Path) {
    casa(home);
    conta(home, "conta2");
    let account = home.join(".claude-conta2");
    rm(&account.join(".claude.json"));
    put(&account.join(".claude.json"), r#"{"projects": {}}"#);
    let lock = account.join(".claude.json.lock");
    mkdirs(&lock);
    mtime(&lock, 1_000_000_000);
}

/// C38/H28: com a guarda da conta presa em exclusivo, o comando espera os 5 s dela antes de recusar;
/// vale também para a conta que não existe.
#[test]
fn a_busy_guard_waits_before_refusing() {
    for (name, account) in [("prep_guard_busy", "conta2"), ("prep_absent_guard_busy", "naoexiste")] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        (scenario(name).build)(&home);
        let mut held = busy(&home, account);
        let started = std::time::Instant::now();
        let out = command(&home, &["--prep".into(), account.into()], &[]).output().unwrap();
        let waited = started.elapsed();
        held.kill().unwrap();
        held.wait().unwrap();
        assert_eq!(out.status.code(), Some(1), "{name}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("a conta está ocupada"), "{name}");
        assert!(waited >= std::time::Duration::from_millis(4500), "{name}: recusou em {waited:?}, sem esperar a guarda");
    }
}

/// C40/H33: quem segura a guarda da conta em compartilhado (outra sessão abrindo) não barra o `--prep`.
#[test]
fn a_shared_holder_of_the_guard_does_not_block_the_prep() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    conta(&home, "conta2");
    let key = AccountKey::new(Provider::Claude, &home.join(".claude-conta2")).unwrap();
    let lock = hangar_server::accounts::AccountLocks::new(home.join(".hangar/account-locks")).path(&key).unwrap();
    mkdirs(lock.parent().unwrap());
    let mut holder = Command::new("flock").arg("-s").arg(&lock).arg("sleep").arg("60").spawn().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while Command::new("flock").arg("-n").arg("-x").arg(&lock).arg("true").status().unwrap().success() {
        assert!(std::time::Instant::now() < deadline, "o flock compartilhado não pegou a guarda");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let out = command(&home, &PREP.map(str::to_owned), &[]).output().unwrap();
    holder.kill().unwrap();
    holder.wait().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

/// C51/C55/H06: a trava das contas vem antes da trava da conta. Com a da conta presa por fora, o comando
/// espera nela já segurando a das contas.
#[test]
fn the_accounts_lock_is_taken_before_the_account_lock() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    conta(&home, "conta2");
    let own = std::fs::OpenOptions::new().read(true).write(true).open(home.join(".claude-conta2/.hangar-conta")).unwrap();
    own.lock().unwrap();
    let mut child = command(&home, &PREP.map(str::to_owned), &[])
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let shared = std::fs::OpenOptions::new().read(true).append(true).create(true).open(home.join(".hangar-contas.lock")).unwrap();
    // Teto generoso: o comando pega a trava das contas logo depois de subir.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let held = loop {
        match shared.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) => break true,
            Ok(()) => shared.unlock().unwrap(),
            Err(std::fs::TryLockError::Error(e)) => panic!("{e}"),
        }
        if std::time::Instant::now() > deadline { break false; }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    own.unlock().unwrap();
    let status = child.wait().unwrap();
    assert!(held, "esperando a trava da conta, o comando não segurava a das contas");
    assert!(status.success());
}

/// C86/C131/C180/H13: o espelho do servidor troca o `settings.json` e o `.claude.json` da conta por um arquivo
/// novo (outro inode), nunca regrava no lugar: o CLI vivo que lê no meio veria o arquivo pela metade.
#[test]
fn the_mirror_replaces_the_account_copies_instead_of_writing_in_place() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    conta(&home, "conta2");
    put(&home.join(".claude-conta2/settings.json"), r#"{"theme": "light"}"#);
    put(&home.join(".claude.json"), r#"{"mcpServers": {"tavily": {}, "novo": {}}}"#);
    let files = ["settings.json", ".claude.json"].map(|f| home.join(".claude-conta2").join(f));
    let before: Vec<u64> = files.iter().map(|f| std::fs::metadata(f).unwrap().ino()).collect();
    let outcome = claude_config::reconcile_account(&home, Some(home.join(".claude.json").as_path()), "conta2", None, EACH);
    assert!(outcome.result.is_ok(), "{:?}", outcome.result);
    assert!(std::fs::read_to_string(&files[0]).unwrap().contains("\"dark\"") && std::fs::read_to_string(&files[1]).unwrap().contains("novo"),
        "o espelho regravou as duas cópias");
    for (file, ino) in files.iter().zip(before) {
        assert_ne!(std::fs::metadata(file).unwrap().ino(), ino, "{} regravado no lugar", file.display());
    }
}

/// C179/K10: um segundo `--prep` sem nada a mudar não regrava o `settings.json` nem o `.claude.json` da
/// conta (mesmo inode e mtime): a adoção da reserva pré-aquecida compara a marca deles.
#[test]
fn a_second_prep_with_nothing_to_change_rewrites_nothing() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    conta(&home, "conta2");
    put(&home.join(".claude.json"), r#"{"mcpServers": {"tavily": {}, "novo": {}}}"#);
    let prep = || {
        let out = command(&home, &PREP.map(str::to_owned), &[]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    };
    prep();
    let files = ["settings.json", ".claude.json"].map(|f| home.join(".claude-conta2").join(f));
    let stamp = || files.iter().map(|f| { let m = std::fs::metadata(f).unwrap(); (m.ino(), m.mtime(), m.mtime_nsec()) }).collect::<Vec<_>>();
    let before = stamp();
    prep();
    assert_eq!(stamp(), before, "o segundo --prep regravou a cópia da conta");
}

/// C186/D16: com avisos e projeto, o diário leva só os campos do contrato: nenhum texto de aviso, nome de
/// projeto, nome de arquivo ou argumento.
#[test]
fn the_diary_carries_no_warning_text_project_or_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    (scenario("prep_shared_link_and_modes").build)(&home);
    let out = command(&home, &["--prep".into(), "conta2".into(), "projeto-secreto".into()], &[]).output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && stderr.contains("sobrescreveu theme"), "o cenário avisa: {stderr}");
    let (_, raw) = diary(&home, &["conta2".to_owned()].into());
    assert!(raw.len() >= 7, "o diário da reconciliação foi gravado: {raw:?}");
    // Os do evento e o envelope que o diário põe em toda linha (`ts`, `backend`, `pid_backend`, `origem`).
    let allowed = ["evento", "nivel", "provider", "operacao", "etapa", "conta_id", "codigo", "quantidade", "ms", "erro_tipo", "errno",
        "ts", "backend", "pid_backend", "origem"];
    for event in &raw {
        let extra: Vec<&String> = event.as_object().unwrap().keys().filter(|k| !allowed.contains(&k.as_str())).collect();
        assert!(extra.is_empty(), "campo fora do contrato {extra:?} em {event}");
        let text = event.to_string();
        for leak in ["projeto-secreto", "CLAUDE.md", "settings.json", "theme", "sobrescreveu", "conta2", "--prep", "dotfiles"] {
            assert!(!text.contains(leak), "o diário leva {leak:?}: {text}");
        }
    }
}

/// C93: a mudança da conta entra no arquivo dos dotfiles no lugar (mesmo inode e modo), e o atalho do
/// `~/.claude` continua atalho. O cenário `prep_shared_link_and_modes` não vê o inode.
#[test]
fn the_change_goes_into_the_linked_shared_file_in_place() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    (scenario("prep_shared_link_and_modes").build)(&home);
    let dotfile = home.join("dotfiles/CLAUDE.md");
    let before = std::fs::metadata(&dotfile).unwrap().ino();
    let out = command(&home, &PREP.map(str::to_owned), &[]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let after = std::fs::metadata(&dotfile).unwrap();
    assert_eq!((after.ino(), after.mode() & 0o777), (before, 0o600), "o arquivo dos dotfiles foi trocado, não regravado");
    assert_eq!(std::fs::read_to_string(&dotfile).unwrap(), "# editado na conta");
    assert!(std::fs::symlink_metadata(home.join(".claude/CLAUDE.md")).unwrap().file_type().is_symlink());
}

/// D21: com a trava do `.claude.json` da conta presa por outro processo o espelho dos MCP grava sem ela,
/// e o log diz qual trava e por quê.
#[test]
fn the_mcp_mirror_without_the_config_lock_writes_and_warns() {
    #[derive(Clone)] struct Capture(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Capture {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> { self.0.lock().unwrap().extend_from_slice(data); Ok(data.len()) }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    stale_config_lock(&home);
    let lock = home.join(".claude-conta2/.claude.json.lock");
    std::fs::remove_dir(&lock).unwrap();
    mkdirs(&lock);
    let file = home.join(".claude-conta2/.claude.json");
    let output = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let capture = Capture(output.clone());
    let subscriber = tracing_subscriber::fmt().without_time().with_ansi(false).with_writer(move || capture.clone()).finish();
    let outcome = tracing::subscriber::with_default(subscriber, || claude_config::reconcile_account(&home, Some(home.join(".claude.json").as_path()), "conta2", None, EACH));
    assert!(outcome.result.is_ok(), "{:?}", outcome.result);
    let copy: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(copy["mcpServers"], json!({"tavily": {}}), "o espelho grava sem a trava");
    let text = String::from_utf8(output.lock().unwrap().clone()).unwrap();
    let line = text.lines().find(|l| l.contains("WARN") && l.contains(&file.display().to_string())).unwrap_or_default();
    assert!(line.contains("trava ocupada"), "o aviso diz o arquivo e o motivo: {text}");
}

/// U9(e): variável de ambiente fora do UTF-8 não derruba o comando.
#[test]
fn a_non_utf8_environment_variable_does_not_crash_the_command() {
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    conta(&home, "conta2");
    let out = command(&home, &["--list".into()], &[]).env("NAO_UTF8", std::ffi::OsStr::from_bytes(b"\xff\xfe")).output().unwrap();
    assert_eq!((out.status.code(), String::from_utf8_lossy(&out.stdout).trim()), (Some(0), "conta2"), "{}", String::from_utf8_lossy(&out.stderr));
}

/// Variável de caminho fora do UTF-8 (aqui o HOME) não vira outro caminho pela conversão com perda: o
/// comando recusa com a frase dele e sai com 126.
#[test]
fn a_non_utf8_path_variable_refuses_the_command() {
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    conta(&home, "conta2");
    let bad = [home.as_os_str().as_bytes(), b"/\xff"].concat();
    let out = command(&home, &PREP.map(str::to_owned), &[]).env("HOME", std::ffi::OsStr::from_bytes(&bad)).output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(126), "{stderr}");
    assert!(stderr.lines().any(|l| l.starts_with("hangar-conta: ") && l.contains("HOME")), "{stderr}");
    assert!(out.stdout.is_empty());
}

/// O `--prep` de terminal não espelha os MCP: com MCP novo e mudado no `~/.claude.json` e a trava do Claude Code
/// largada na conta, a cópia da conta fica intocada (mesmos bytes e inode) e nada é avisado.
#[test]
fn the_prep_command_leaves_the_account_mcp_copy_alone() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    stale_config_lock(&home);
    put(&home.join(".claude.json"), r#"{"mcpServers": {"tavily": {"url": "nova"}, "novo": {}}}"#);
    let file = home.join(".claude-conta2/.claude.json");
    let before = (std::fs::read(&file).unwrap(), std::fs::metadata(&file).unwrap().ino());
    let output = command(&home, &PREP.map(str::to_owned), &[]).output().unwrap();
    let (stdout, stderr) = (String::from_utf8(output.stdout).unwrap(), String::from_utf8(output.stderr).unwrap());
    assert_eq!((output.status.code(), stdout.trim()), (Some(0), home.join(".claude-conta2").to_str().unwrap()), "{stderr}");
    assert_eq!(stderr, "", "o --prep avisou sobre o espelho");
    assert_eq!((std::fs::read(&file).unwrap(), std::fs::metadata(&file).unwrap().ino()), before, "o --prep mexeu na cópia da conta");
}

/// Travas livres mas o prazo da abertura já passado: nada da reconciliação roda, e a recusa é a do limite.
#[test]
fn locks_taken_after_the_opening_deadline_reconcile_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    conta(&home, "conta2");
    let account = home.join(".claude-conta2");
    let limit = std::time::Duration::from_millis(300);
    let wait = claude_config::Wait::Within { limit, deadline: std::time::Instant::now() };
    let outcome = claude_config::reconcile_locked(&home, Some(home.join(".claude.json").as_path()), &account, None, ".hangar-conta", wait);
    match outcome.result {
        Err(ConfigError::Refused(detail)) => assert_eq!(detail, "a reconciliação da conta passou do limite de 0.3 s"),
        other => panic!("esperava a recusa do limite: {other:?}"),
    }
    let events: Vec<(Value, Value, Value)> = outcome.diary.iter().map(|e| (e["evento"].clone(), e["nivel"].clone(), e["codigo"].clone())).collect();
    assert_eq!(events, vec![(json!("conta.reconciliar.fim"), json!("erro"), json!("limite"))], "só o fim no limite: nada da reconciliação rodou");
    assert!(std::fs::symlink_metadata(account.join("skills")).is_err(), "a conta foi religada depois do prazo");
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(96))]

    /// Qualquer argumento sai com um dos códigos do contrato.
    #[test]
    fn any_arguments_end_with_a_contract_code(args in proptest::collection::vec("--prep|--new|--list|--help|-h|conta2|[a-z0-9_/.\\- \n]{0,6}", 0..4)) {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        casa(&home);
        conta(&home, "conta2");
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = claude_config::run(&args, &env_of(&home), &mut out, &mut err);
        proptest::prop_assert!([0, 1, 2, 126].contains(&code), "{args:?} → {code}");
    }
}

// ── a criação pelo app: `POST /api/claude-configs` ──────────────────────────────────────────

/// O handler das contas com elas no HOME dado. Chamado direto, sem `serve_with_state`: as tarefas de
/// fundo do servidor leriam o HOME real do processo de teste.
struct App {
    state: std::sync::Arc<hangar_server::routes::AppState>,
}

async fn app(home: &Path) -> App {
    use hangar_server::{auth::TrustedHosts, config::Config, routes::AppState};
    let mut state = AppState::new(Config { listen: "127.0.0.1:9".parse().unwrap(),
        internal_secret: "contract-internal".into(), auth_token: "contract-only".into(), log_path: None,
        trusted: TrustedHosts::parse("127.0.0.1") });
    state.accounts = hangar_server::accounts::AccountService::new(env_of(home));
    App { state: std::sync::Arc::new(state) }
}

/// `POST /api/claude-configs`; com `timeout` estourado, o future do handler é largado no meio (o
/// pedido cancelado) e o resultado é `None`.
async fn create(app: &App, name: &str, timeout: std::time::Duration) -> Option<(u16, Value)> {
    use http_body_util::BodyExt;
    let request = axum::http::Request::post("/api/claude-configs").header("content-type", "application/json")
        .body(axum::body::Body::from(json!({"nome": name}).to_string())).unwrap();
    let response = tokio::time::timeout(timeout, hangar_server::accounts::http::public(app.state.clone(), request)).await.ok()?;
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Some((status, serde_json::from_slice(&bytes).unwrap_or(Value::Null)))
}

/// O modo dos arquivos criados no processo segue o umask dele; as fixtures foram gravadas com 022.
fn umask_022() {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let umask = status.lines().find_map(|l| l.strip_prefix("Umask:")).map(str::trim);
    assert_eq!(umask, Some("0022"), "o modo dos arquivos novos é comparado com a tabela, sob umask 022");
}

/// A criação pelo app chega ao mesmo estado final do comando (o marcador só no fim e o modo da pasta são
/// D8 e D16).
async fn check_http(name: &str) {
    umask_022();
    let expected = fixture(name);
    let scenario = scenario(name);
    let dir = tempfile::Builder::new().prefix("conta-http-").tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    (scenario.build)(&home);
    let app = app(&home).await;
    let mut accounts = std::collections::BTreeSet::new();
    for (i, (step, want)) in scenario.steps.iter().zip(expected["steps"].as_array().unwrap()).enumerate() {
        let Step::Cli(args) = step else { panic!("{name}: cenário de criação com passo de disco") };
        if args[0] == "--list" { continue; }
        assert_eq!(args[0], "--new", "{name}[{i}]");
        accounts.insert(args[1].clone());
        let (status, body) = create(&app, &args[1], std::time::Duration::from_secs(30)).await.unwrap();
        let stderr = want["stderr"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect::<Vec<_>>().join("\n");
        let body = serde_json::from_str::<Value>(&norm(&body.to_string(), &home)).unwrap();
        match (want["exit"].as_i64(), stderr.strip_prefix("hangar-conta: ")) {
            (Some(0), _) => assert_eq!((status, body), (200, json!({"path": format!("<HOME>/.claude-{}", args[1]), "label": args[1],
                "active": false})), "{name}[{i}]"),
            (_, Some(detail)) if detail.starts_with("já existe ") => assert_eq!((status, body), (409, json!({"detail": detail})), "{name}[{i}]"),
            (_, Some(detail)) if detail.starts_with("nome:") => assert_eq!(status, 422, "{name}[{i}] {body}"),
            // U9(b): a mensagem leva o motivo que o comando mostraria no mesmo cenário.
            _ => {
                let cli = run(name);
                let reason = cli.steps[i]["stderr"].as_array().and_then(|l| l.last()).and_then(Value::as_str)
                    .and_then(|l| l.strip_prefix("hangar-conta: ")).unwrap_or_else(|| panic!("{name}[{i}]: o comando não recusou"));
                assert_eq!((status, body), (500, json!({"detail": {"code": "account_prepare_failed", "params": {},
                    "msg": format!("não foi possível preparar a conta: {reason}")}})), "{name}[{i}] tabela: {stderr}");
            }
        }
    }
    let tree = tree(&home);
    let (diary, _) = diary(&home, &accounts);
    unlock(&home);
    assert_tree(name, &expected["tree"], &tree);
    assert_eq!(expected["diary"], json!(diary), "{name}: diário");
}

macro_rules! http_scenarios {
    ($($test:ident => $name:literal),* $(,)?) => { $( #[tokio::test(flavor = "multi_thread", worker_threads = 2)] async fn $test() { check_http($name).await } )* };
}

http_scenarios!(
    http_new_complete => "new_complete", http_new_existing_dir => "new_existing_dir", http_new_broken_symlink => "new_broken_symlink",
    http_new_invalid_names => "new_invalid_names", http_new_without_shared => "new_without_shared",
    http_new_symlink_refused => "new_symlink_refused", http_new_claude_json_truncated => "new_claude_json_truncated",
    http_new_claude_json_not_object => "new_claude_json_not_object", http_new_claude_json_unreadable => "new_claude_json_unreadable",
    http_new_without_claude_json => "new_without_claude_json", http_new_seed_format => "new_seed_format",
);

/// `conta --new` pelo comando: código de saída e as linhas do stderr.
fn cli_new(home: &Path, name: &str) -> (i32, Vec<String>) {
    let output = command(home, &["--new".to_owned(), name.to_owned()], &[]).output().unwrap();
    (output.status.code().unwrap(), String::from_utf8(output.stderr).unwrap().lines().map(str::to_owned).collect())
}

/// Falha da criação da conta Claude pelo comando e pelo app: 500 com o motivo e o caminho, nunca a frase
/// da conta Codex.
async fn assert_create_failed(home: &Path, name: &str, path: &Path, reason: &str) {
    let (exit, stderr) = cli_new(home, name);
    assert_eq!(exit, 1, "{stderr:?}");
    let line = stderr.last().map(String::as_str).unwrap_or_default();
    assert!(line.starts_with("hangar-conta: ") && line.contains(&path.display().to_string()) && line.contains(reason)
        && !line.contains("Codex"), "{stderr:?}");
    let app = app(home).await;
    let (status, body) = create(&app, name, std::time::Duration::from_secs(30)).await.unwrap();
    assert_eq!((status, body["detail"]["code"].as_str()), (500, Some("account_prepare_failed")), "{body}");
    let msg = body["detail"]["msg"].as_str().unwrap_or_default();
    assert!(msg.contains(&path.display().to_string()) && msg.contains(reason) && !msg.contains("Codex"), "{body}");
}

/// U5: a pasta da conta Claude que não pôde ser criada (HOME sem escrita) diz o motivo e o caminho.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_claude_folder_that_cannot_be_created_says_why_and_where() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    mkdirs(&home.join(".hangar/account-locks"));
    chmod(&home, 0o500);
    assert_create_failed(&home, "nova", &home.join(".claude-nova"), "Permission denied").await;
    unlock(&home);
    assert!(!home.join(".claude-nova").exists());
}

/// U5: a guarda da conta Claude que falha por erro de disco é 500 com o motivo; ocupada continua 409, e
/// a conta Codex não muda.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_guard_that_fails_on_disk_is_not_a_busy_account() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    put(&home.join(".hangar"), "não é pasta");
    assert_create_failed(&home, "nova", &home.join(".claude-nova"), "Not a directory").await;
    let codex = hangar_server::accounts::AccountService::new(env_of(&home))
        .create(Provider::Codex, "c2", |_| Ok(())).err().map(|e| (e.status, e.code));
    assert_eq!(codex, Some((409, "account_busy")), "a conta Codex não muda");
    rm(&home.join(".hangar"));
    let key = AccountKey::new(Provider::Claude, &home.join(".claude-nova")).unwrap();
    let locks = hangar_server::accounts::AccountLocks::new(home.join(".hangar/account-locks"));
    let _held = locks.try_acquire(&key, hangar_server::accounts::GuardMode::Exclusive).unwrap();
    let app = app(&home).await;
    let (status, body) = create(&app, "nova", std::time::Duration::from_secs(30)).await.unwrap();
    assert_eq!((status, body["detail"]["code"].as_str()), (409, Some("account_busy")), "{body}");
}

/// O preparo da pasta pendente deixa a publicação para a criação: sem marcador e com a pendência, o
/// `settings.json` copiado e real, sem as credenciais do principal e `projects/` real.
#[test]
fn the_seed_prepares_the_pending_folder_and_leaves_publication_to_the_creation() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    let account = home.join(".claude-fresh");
    put(&account.join(".hangar-account-pending"), "");
    assert!(claude_config::seed(&home, Some(home.join(".claude.json").as_path()), &account).result.is_ok());
    let meta = |p: &str| std::fs::symlink_metadata(account.join(p));
    assert!(meta("settings.json").unwrap().is_file());
    assert!(meta(".credentials.json").is_err());
    assert!(meta("projects").unwrap().is_dir());
    assert!(meta(".hangar-conta").is_err(), "publicar o marcador é da criação");
    assert!(meta(".hangar-account-pending").unwrap().is_file());
}

/// Pedido cancelado no meio do preparo: a criação segue até o fim com a guarda da conta presa (a
/// exclusão espera) e solta a guarda só depois de publicar a conta.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_creation_keeps_the_guard_until_the_seed_ends() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    casa(&home);
    let holder = std::fs::OpenOptions::new().read(true).append(true).create(true).open(home.join(".hangar-contas.lock")).unwrap();
    holder.lock().unwrap();
    let app = app(&home).await;
    let cancelled = create(&app, "fresh", std::time::Duration::from_millis(500)).await;
    assert!(cancelled.is_none(), "o pedido devia ficar preso no preparo e ser largado: {cancelled:?}");
    let account = home.join(".claude-fresh");
    let key = AccountKey::new(Provider::Claude, &account).unwrap();
    let locks = hangar_server::accounts::AccountLocks::new(home.join(".hangar/account-locks"));
    assert!(locks.try_acquire(&key, hangar_server::accounts::GuardMode::Exclusive).is_err(), "a guarda soltou com o pedido cancelado");
    assert!(!account.join(".hangar-conta").exists());
    holder.unlock().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !account.join(".hangar-conta").exists() {
        assert!(std::time::Instant::now() < deadline, "a criação não terminou depois de soltar a trava");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while locks.try_acquire(&key, hangar_server::accounts::GuardMode::Exclusive).is_err() {
        assert!(std::time::Instant::now() < deadline, "a guarda ficou presa depois de publicar");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}
