//! A lista de sessões vivas que o `nav-hook` junta à dica do navegador: o mesmo texto do hook Python
//! `hangar-sessoes.py`, com as sessões sem terminal do Claude e do Codex, e uma listagem só do `tmux`.
use hangar_agent_hooks::{Context, handle, nav};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const HEADER: &str = concat!(
    "[hangar] Nomes REAIS das sessões vivas — são estes que o usuário vê e cita. O ListAgents mostra apelidos ",
    "inventados a partir do diretório (a sessão `hangar-2` aparece lá como `hangar-2f`, `/tmp` vira `tmp-03`). ",
    "Para falar com uma destas sessões use `hangar-send <nome> \"...\"` com o nome desta lista: o ",
    "SendMessage só aceita os apelidos e recusa o nome real.",
);
const LIST_PANES: &str = "list-panes|-a|-F|#{pane_id}\t#{session_name}\t#{@cp_hidden}|";

/// Sem `tmux` no `PATH` (pasta vazia): nada do multiplexador real entra no teste.
fn context(root: &Path) -> Context {
    let empty = root.join("empty");
    fs::create_dir_all(&empty).unwrap();
    let mut vars = BTreeMap::new();
    vars.insert("CLAUDE_CONFIG_DIR".to_owned(), root.join("cfg").to_string_lossy().into_owned());
    vars.insert("PATH".to_owned(), empty.to_string_lossy().into_owned());
    Context { home: Some(root.join("home")), vars }
}

fn prompt(text: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"hook_event_name": "UserPromptSubmit", "session_id": "s", "prompt": text})).unwrap()
}

fn sidecar(root: &Path, dir: &str, file: &str, meta: Value) {
    let dir = root.join("home/.hangar").join(dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(file), serde_json::to_vec(&meta).unwrap()).unwrap();
}

/// O contexto que o agente recebe; uma linha JSON só, ou nada.
fn context_text(stdin: &[u8], ctx: &Context) -> Option<String> {
    let out = handle("nav-hook", stdin, ctx).unwrap();
    assert_eq!(out.code, 0);
    assert!(out.stderr.is_empty(), "{out:?}");
    if out.stdout.is_empty() {
        return None;
    }
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(text.matches('\n').count(), 1, "uma linha: {text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["hookSpecificOutput"]["hookEventName"], "UserPromptSubmit");
    Some(value["hookSpecificOutput"]["additionalContext"].as_str().unwrap().to_owned())
}

fn listed(lines: &[&str]) -> String {
    format!("{HEADER}\n{}", lines.join("\n"))
}

/// Duas sessões sem terminal (Claude e Codex) e as do multiplexador.
fn world(root: &Path) {
    sidecar(root, "claude-headless", "zeta.json", json!({"name": "zeta", "cwd": "/z", "key": "k-zeta"}));
    sidecar(root, "codex-sessions", "alfa.json", json!({"name": "alfa", "cwd": "/a", "key": "k-alfa"}));
}

#[test]
fn headless_sessions_of_claude_and_codex_come_with_name_and_cwd() {
    let root = tempfile::tempdir().unwrap();
    world(root.path());
    sidecar(root.path(), "claude-headless", "torto.json", json!(["não é objeto"]));
    fs::write(root.path().join("home/.hangar/claude-headless/meio.json"), "{\"name\": \"me").unwrap();
    sidecar(root.path(), "claude-headless", "sem-nome.json", json!({"name": "  ", "cwd": "/x"}));
    assert_eq!(context_text(&prompt("oi"), &context(root.path())).unwrap(), listed(&["- alfa — /a", "- zeta — /z"]));
}

/// Aviso automático do sistema não leva a lista: não é a pessoa citando uma sessão.
#[test]
fn a_system_notification_gets_no_list() {
    let root = tempfile::tempdir().unwrap();
    world(root.path());
    let ctx = context(root.path());
    assert!(context_text(&prompt("<task-notification>\n<task-id>x</task-id>"), &ctx).is_none());
    assert!(context_text(&prompt("oi"), &ctx).is_some());
}

#[test]
fn nothing_alive_and_other_events_say_nothing() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(context_text(&prompt("oi"), &context(root.path())), None);
    world(root.path());
    let stop = serde_json::to_vec(&json!({"hook_event_name": "Stop", "session_id": "s"})).unwrap();
    assert_eq!(context_text(&stop, &context(root.path())), None);
    assert_eq!(context_text(b"{x", &context(root.path())), None);
}

#[test]
fn you_by_the_key_in_a_sidecar_of_either_agent() {
    let root = tempfile::tempdir().unwrap();
    world(root.path());
    let mut ctx = context(root.path());
    ctx.vars.insert("CP_SESSION_KEY".into(), "k-zeta".into());
    assert_eq!(context_text(&prompt("oi"), &ctx).unwrap(), listed(&["- alfa — /a", "- zeta (você) — /z"]));
    ctx.vars.remove("CP_SESSION_KEY");
    ctx.vars.insert("HANGAR_CANO_KEY".into(), "k-alfa".into());
    assert_eq!(context_text(&prompt("oi"), &ctx).unwrap(), listed(&["- alfa (você) — /a", "- zeta — /z"]));
}

/// No Claude cada conversa recebe a lista inteira uma vez; depois só o que mudou, e nada quando nada mudou.
#[test]
fn claude_gets_the_list_once_and_then_only_what_changed() {
    let root = tempfile::tempdir().unwrap();
    world(root.path());
    for n in 0..4 {
        sidecar(root.path(), "claude-headless", &format!("fixa-{n}.json"), json!({"name": format!("fixa-{n}"), "cwd": "/f"}));
    }
    let mut ctx = context(root.path());
    ctx.vars.insert("CP_PROVIDER".into(), "claude".into());
    let whole = context_text(&prompt("oi"), &ctx).unwrap();
    assert!(whole.starts_with(HEADER) && whole.contains("- alfa — /a"), "{whole}");
    assert_eq!(context_text(&prompt("de novo"), &ctx), None);

    fs::remove_file(root.path().join("home/.hangar/codex-sessions/alfa.json")).unwrap();
    sidecar(root.path(), "claude-headless", "nova.json", json!({"name": "nova", "cwd": "/n"}));
    let changed = context_text(&prompt("e agora"), &ctx).unwrap();
    assert!(changed.contains("- nova — /n") && changed.contains("alfa"), "{changed}");
    assert!(!changed.contains("fixa-0") && !changed.contains(HEADER), "{changed}");
    assert_eq!(context_text(&prompt("e agora"), &ctx), None);
}

/// A compactação tira a lista do contexto: o próximo prompt a leva inteira. A retomada a conserva.
#[test]
fn a_compacted_conversation_gets_the_whole_list_again() {
    let root = tempfile::tempdir().unwrap();
    world(root.path());
    let mut ctx = context(root.path());
    ctx.vars.insert("CP_PROVIDER".into(), "claude".into());
    let whole = context_text(&prompt("oi"), &ctx);
    let start = |source: &str| {
        let event = serde_json::to_vec(&json!({"hook_event_name": "SessionStart", "session_id": "s", "source": source})).unwrap();
        handle("state-hook", &event, &ctx).unwrap();
    };
    start("resume");
    assert_eq!(context_text(&prompt("oi"), &ctx), None);
    start("compact");
    assert_eq!(context_text(&prompt("oi"), &ctx), whole);
}

/// A conversa troca de conta no limite e volta: o que ela já recebeu segue a conversa, não a pasta da conta.
#[test]
fn the_sent_list_follows_the_conversation_across_accounts() {
    let root = tempfile::tempdir().unwrap();
    world(root.path());
    let mut ctx = context(root.path());
    ctx.vars.insert("CP_PROVIDER".into(), "claude".into());
    assert!(context_text(&prompt("oi"), &ctx).is_some());
    ctx.vars.insert("CLAUDE_CONFIG_DIR".to_owned(), root.path().join("outra").to_string_lossy().into_owned());
    sidecar(root.path(), "claude-headless", "nova.json", json!({"name": "nova", "cwd": "/n"}));
    let changed = context_text(&prompt("na outra conta"), &ctx).unwrap();
    assert!(changed.contains("- nova — /n") && !changed.contains(HEADER), "{changed}");
    ctx.vars.insert("CLAUDE_CONFIG_DIR".to_owned(), root.path().join("cfg").to_string_lossy().into_owned());
    fs::remove_file(root.path().join("home/.hangar/claude-headless/nova.json")).unwrap();
    let back = context_text(&prompt("de volta"), &ctx).unwrap();
    assert!(back.contains("Saíram: nova"), "{back}");
    assert!(root.path().join("home/.hangar/roster/s.json").exists());
}

#[cfg(unix)]
mod multiplexer {
    use super::*;

    /// `tmux` falso: anota cada chamada numa linha e responde `list-panes`, `list-sessions` e `show-environment`.
    fn stub(root: &Path, ctx: &mut Context, panes: &str, environment: Option<&str>) {
        let stubs = root.join("stubs");
        fs::create_dir_all(&stubs).unwrap();
        fs::write(stubs.join("panes.out"), panes).unwrap();
        if let Some(environment) = environment {
            fs::write(stubs.join("env.out"), environment).unwrap();
        }
        let script = stubs.join("tmux");
        // Escrito por outro processo: um filho de outro teste herdaria o arquivo aberto, e executá-lo daria ETXTBSY.
        let source = stubs.join("tmux.conteudo");
        fs::write(&source, concat!(
            "#!/bin/sh\nd=$(dirname \"$0\")\nprintf '%s|' \"$@\" >> \"$d/tmux.argv\"\necho >> \"$d/tmux.argv\"\n",
            "case \"$1\" in list-panes) cat \"$d/panes.out\";; list-sessions) cat \"$d/sessions.out\";; show-environment) cat \"$d/env.out\";; esac\n",
        )).unwrap();
        assert!(std::process::Command::new("install").args(["-m", "755"]).arg(&source).arg(&script).status().unwrap().success());
        ctx.vars.insert("PATH".into(), format!("{}:/usr/bin:/bin", stubs.display()));
    }

    fn calls(root: &Path) -> Vec<String> {
        fs::read_to_string(root.join("stubs/tmux.argv")).unwrap_or_default().lines().map(str::to_owned).collect()
    }

    #[test]
    fn terminal_sessions_join_the_list_without_the_internal_ones_in_one_call() {
        let root = tempfile::tempdir().unwrap();
        world(root.path());
        let mut ctx = context(root.path());
        stub(root.path(), &mut ctx, "%1\tbeta\n%2\tterm-cp-7f3a\n%3\tzeta\n%4\tbeta\n", None);
        assert_eq!(context_text(&prompt("oi"), &ctx).unwrap(), listed(&["- alfa — /a", "- beta", "- zeta — /z"]));
        assert_eq!(calls(root.path()), vec![LIST_PANES.to_owned()]);
    }

    /// Sessão marcada `@cp_hidden` (shell separado, terminal de atalho) a pessoa não vê; o psmux devolve
    /// o formato cru quando a opção não existe.
    #[test]
    fn hidden_sessions_stay_out() {
        let root = tempfile::tempdir().unwrap();
        let mut ctx = context(root.path());
        stub(root.path(), &mut ctx, "%1\tbeta\t\n%2\tterm-beta\t1\n%3\tshortcut-hangar-9a\t1\r\n%4\tgama\t#{@cp_hidden}\r\n", None);
        assert_eq!(context_text(&prompt("oi"), &ctx).unwrap(), listed(&["- beta", "- gama"]));
    }

    #[test]
    fn you_by_the_only_pane_without_a_key() {
        let root = tempfile::tempdir().unwrap();
        let mut ctx = context(root.path());
        stub(root.path(), &mut ctx, "%1\tbeta\n%2\tgama\n", None);
        ctx.vars.insert("TMUX_PANE".into(), "%1".into());
        assert_eq!(context_text(&prompt("oi"), &ctx).unwrap(), listed(&["- beta (você)", "- gama"]));
        assert_eq!(calls(root.path()), vec![LIST_PANES.to_owned()], "sem chave não há o que conferir");
    }

    /// No psmux todo pane é `%1` e cada sessão tem servidor próprio: o pid no `TMUX` diz qual é esta,
    /// mesmo com o spec da abertura num nome que agora é de outra sessão.
    #[test]
    fn a_repeated_pane_is_resolved_by_the_psmux_server_pid() {
        let root = tempfile::tempdir().unwrap();
        let specs = root.path().join("home/.hangar/session-specs");
        fs::create_dir_all(&specs).unwrap();
        fs::write(specs.join("k-gama.json"), r#"{"key": "k-gama", "name": "beta"}"#).unwrap();
        let mut ctx = context(root.path());
        stub(root.path(), &mut ctx, "%1\tbeta\r\n%1\tgama\r\n", None);
        fs::write(root.path().join("stubs/sessions.out"), "111\tbeta\r\n222\tgama\r\n").unwrap();
        ctx.vars.insert("TMUX_PANE".into(), "%1".into());
        ctx.vars.insert("TMUX".into(), r"C:\Users\x\AppData\Local\Temp\psmux-222\default,0,0".into());
        ctx.vars.insert("CP_SESSION_KEY".into(), "k-gama".into());
        assert_eq!(context_text(&prompt("oi"), &ctx).unwrap(), listed(&["- beta", "- gama (você)"]));
        assert_eq!(calls(root.path()), vec![LIST_PANES.to_owned(), "list-sessions|-F|#{pid}\t#{session_name}|".to_owned()]);
    }

    /// O psmux repete `%N` entre sessões: pane em duas, ninguém é "você".
    #[test]
    fn a_repeated_pane_is_nobody() {
        let root = tempfile::tempdir().unwrap();
        let mut ctx = context(root.path());
        stub(root.path(), &mut ctx, "%1\tbeta\n%1\tgama\n", None);
        ctx.vars.insert("TMUX_PANE".into(), "%1".into());
        assert_eq!(context_text(&prompt("oi"), &ctx).unwrap(), listed(&["- beta", "- gama"]));
    }

    #[test]
    fn a_key_the_pane_session_does_not_carry_is_nobody() {
        let root = tempfile::tempdir().unwrap();
        let mut ctx = context(root.path());
        stub(root.path(), &mut ctx, "%1\tbeta\n", Some("CP_SESSION_KEY=outra\n"));
        ctx.vars.insert("TMUX_PANE".into(), "%1".into());
        ctx.vars.insert("CP_SESSION_KEY".into(), "k-beta".into());
        assert_eq!(context_text(&prompt("oi"), &ctx).unwrap(), listed(&["- beta"]));
        assert_eq!(calls(root.path()), vec![LIST_PANES.to_owned(), "show-environment|-t|=beta|CP_SESSION_KEY|".to_owned()]);
    }

    /// O spec da abertura com o nome do pane confirma a chave sem outra chamada ao `tmux`; com outro
    /// nome (gravado antes de um rename que não chegou nele), vale o ambiente da sessão.
    #[test]
    fn the_opening_spec_confirms_the_key_before_the_environment() {
        let root = tempfile::tempdir().unwrap();
        let specs = root.path().join("home/.hangar/session-specs");
        fs::create_dir_all(&specs).unwrap();
        fs::write(specs.join("k-beta.json"), r#"{"key": "k-beta", "name": "beta"}"#).unwrap();
        let mut ctx = context(root.path());
        stub(root.path(), &mut ctx, "%1\tbeta\n", None);
        ctx.vars.insert("TMUX_PANE".into(), "%1".into());
        ctx.vars.insert("CP_SESSION_KEY".into(), "k-beta".into());
        assert_eq!(context_text(&prompt("oi"), &ctx).unwrap(), listed(&["- beta (você)"]));
        assert_eq!(calls(root.path()), vec![LIST_PANES.to_owned()]);

        fs::write(specs.join("k-beta.json"), r#"{"key": "k-beta", "name": "antigo"}"#).unwrap();
        fs::remove_file(root.path().join("stubs/tmux.argv")).unwrap();
        fs::write(root.path().join("stubs/env.out"), "CP_SESSION_KEY=k-beta\n").unwrap();
        assert_eq!(context_text(&prompt("oi"), &ctx).unwrap(), listed(&["- beta (você)"]));
        assert_eq!(calls(root.path()), vec![LIST_PANES.to_owned(), "show-environment|-t|=beta|CP_SESSION_KEY|".to_owned()]);
    }

    /// O psmux ignora o alvo do `show-environment` e lista todas, com `\r\n`: vale a linha igual.
    #[test]
    fn the_environment_is_read_line_by_line() {
        let root = tempfile::tempdir().unwrap();
        let mut ctx = context(root.path());
        stub(root.path(), &mut ctx, "%1\tbeta\r\n%2\tgama\r\n", Some("CP_SESSION_KEY=k-gama\r\nCP_SESSION_KEY=k-beta\r\n"));
        ctx.vars.insert("TMUX_PANE".into(), "%1".into());
        ctx.vars.insert("CP_SESSION_KEY".into(), "k-beta".into());
        assert_eq!(context_text(&prompt("oi"), &ctx).unwrap(), listed(&["- beta (você)", "- gama"]));
    }

    /// Com o app no ar, a dica do navegador e a lista saem no mesmo JSON, e o `tmux` é chamado uma vez
    /// para o pane da dica e para a lista.
    #[test]
    fn the_browser_hint_and_the_list_share_one_json_and_one_listing() {
        let root = tempfile::tempdir().unwrap();
        let nav_dir = root.path().join("home/.hangar/nav");
        fs::create_dir_all(&nav_dir).unwrap();
        fs::write(nav_dir.join("_srv.json"), format!("{{\"pid\": {}}}", std::process::id())).unwrap();
        fs::write(nav_dir.join("beta.json"), r#"{"chave": "beta", "url": "http://localhost:5173/"}"#).unwrap();
        let mut ctx = context(root.path());
        stub(root.path(), &mut ctx, "%1\tbeta\n", None);
        ctx.vars.insert("TMUX_PANE".into(), "%1".into());
        let hint = nav::text(Some("http://localhost:5173/"), false);
        assert_eq!(context_text(&prompt("roda os testes"), &ctx).unwrap(), format!("{hint}\n\n{}", listed(&["- beta (você)"])));
        assert_eq!(calls(root.path()), vec![LIST_PANES.to_owned()]);
    }
}
