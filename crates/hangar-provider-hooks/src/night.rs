//! Modo noite na guarda: a ação que só o dono libera é barrada e anotada para o relatório da volta. Comando dentro de um
//! arquivo de script passa: a guarda só lê o que o agente digitou.
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use hangar_night::{Event, Journal, Kind, Member, Night, Reading};
use serde_json::Value;

use super::{SHELLS, head, segments, tokens};

/// Os conectores ligados direto na conta do Claude e o controle da tela, que não passam pelo MCP do Hangar.
const CONNECTORS: &str = "mcp__claude_ai_";
const SCREEN: &str = "mcp__hangar-computer-control__";
const PROTECTED: &[&str] = &["main", "master", "develop"];
const DETAIL_CHARS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum What { Merge, Eas, Delete, ForcePush, Restart, Window, Message, Mode }

impl What {
    fn key(self) -> &'static str {
        match self {
            Self::Merge => "merge", Self::Eas => "eas", Self::Delete => "delete", Self::ForcePush => "force_push",
            Self::Restart => "restart", Self::Window => "window", Self::Message => "message", Self::Mode => "mode",
        }
    }
    fn why(self) -> &'static str {
        match self {
            Self::Merge => "o merge desta sessão não foi liberado", Self::Eas => "o build no EAS gasta a cota do mês",
            Self::Delete => "apagar arquivo, branch ou dado espera o dono", Self::ForcePush => "push forçado espera o dono",
            Self::Restart => "reiniciar, atualizar ou desligar espera o dono", Self::Window => "abrir janela ou programa na tela espera o dono",
            Self::Message => "escrever em nome do dono espera por ele", Self::Mode => "só o dono muda o modo noite",
        }
    }
}

pub(crate) fn watches(tool: &str) -> bool { tool.starts_with(CONNECTORS) || tool.starts_with(SCREEN) }

/// O motivo da recusa com o modo ligado para esta sessão. Estado ilegível barra igual: abrir no escuro perderia a trava.
pub(crate) fn verdict(tool: &str, input: &Value, cwd: Option<&str>) -> Option<String> {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let key = var("CP_SESSION_KEY").or_else(|| var("HANGAR_CANO_KEY"));
    let name = var("CP_SESSION_NAME");
    if key.is_none() && name.is_none() { return None; }
    let home = std::env::home_dir()?;
    let now = chrono::Utc::now().timestamp_millis() as f64 / 1000.0;
    let (night, found): (Option<Night>, (String, Member)) = match hangar_night::read(&home) {
        Reading::Off => return None,
        Reading::Unreadable => (None, Default::default()),
        Reading::On(night) => { let found = hangar_night::member(&night, key.as_deref(), name.as_deref(), now)?; (Some(night), found) }
    };
    let (key, member) = found;
    let (what, detail) = classify(tool, input, cwd, member.can_merge)?;
    let detail: String = detail.chars().take(DETAIL_CHARS).collect();
    let Some(night) = night else {
        return Some(format!("MODO NOITE: o estado do modo está ilegível, então a ação fica barrada ({}).", what.why()));
    };
    let event = Event { at: now, key, session: member.name, kind: Kind::Blocked { what: what.key().to_owned(), detail } };
    let noted = match Journal::new(&home, &night.id).append(&event) {
        Ok(()) => "Já está anotado no relatório da volta",
        Err(_) => "NÃO consegui anotar no relatório: diga isto na sua resposta final",
    };
    Some(format!("MODO NOITE: {}. {noted}. Não procure outro caminho: siga com uma parte do trabalho que não dependa disto.", what.why()))
}

fn classify(tool: &str, input: &Value, cwd: Option<&str>, can_merge: bool) -> Option<(What, String)> {
    if let Some(action) = tool.strip_prefix(SCREEN) {
        return (!["ver_tela", "estado"].contains(&action)).then(|| (What::Window, action.to_owned()));
    }
    if tool.starts_with(CONNECTORS) {
        let action = tool.rsplit("__").next().unwrap_or(tool).to_lowercase();
        const READS: &[&str] = &["get", "list", "search", "read", "fetch", "find", "query", "describe", "guide", "view", "check", "lookup"];
        return (!action.split(['_', '-']).any(|word| READS.contains(&word))).then_some((What::Message, action));
    }
    if !["Bash", "PowerShell"].contains(&tool) { return None; }
    command(input["command"].as_str()?, cwd.map(PathBuf::from), can_merge, 0)
}

fn command(text: &str, mut cwd: Option<PathBuf>, can_merge: bool, depth: u8) -> Option<(What, String)> {
    for segment in segments(text) {
        let words = tokens(&segment);
        let (name, args) = head(&words);
        let name = name.to_ascii_lowercase();
        if name.is_empty() { continue; }
        let detail = || std::iter::once(name.as_str()).chain(args.iter().map(String::as_str)).collect::<Vec<_>>().join(" ");
        if ["cd", "pushd", "set-location"].contains(&name.as_str()) {
            cwd = args.first().and_then(|dir| resolve(dir, cwd.as_deref()));
            continue;
        }
        let nested = if SHELLS.contains(&name.as_str()) && name != "eval" {
            args.iter().position(|t| t.starts_with('-') && !t.starts_with("--") && t.contains('c')).and_then(|i| args.get(i + 1)).cloned()
        } else if name == "eval" || name == "xargs" { Some(args.iter().skip_while(|t| name == "xargs" && t.starts_with('-')).cloned().collect::<Vec<_>>().join(" ")) }
        else if name == "ssh" { args.last().filter(|t| t.contains(' ')).cloned() }
        else { None };
        if let Some(script) = nested.filter(|_| depth < 3) {
            // Noutra máquina ou com argumentos vindos da entrada, a pasta daqui não vale.
            let place = if ["ssh", "xargs"].contains(&name.as_str()) { None } else { cwd.clone() };
            if let Some(found) = command(&script, place, can_merge, depth + 1) { return Some(found); }
            continue;
        }
        if let Some(what) = program(&name, args, &segment, cwd.as_deref(), can_merge) { return Some((what, detail())); }
    }
    None
}

fn has(args: &[String], wanted: &[&str]) -> bool { args.iter().any(|a| wanted.contains(&a.as_str())) }

/// Letra numa opção curta, sozinha ou junta com outras: `-xdf` tem `f`.
fn short(args: &[String], letter: char) -> bool {
    args.iter().any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains(letter))
}

fn program(name: &str, args: &[String], segment: &str, cwd: Option<&Path>, can_merge: bool) -> Option<What> {
    let lower = segment.to_ascii_lowercase();
    match name {
        "git" => return git(args, cwd, can_merge),
        "gh" => return gh(args, &lower, can_merge),
        "glab" => {
            let sub: Vec<&str> = args.iter().map(String::as_str).filter(|a| !a.starts_with('-')).take(2).collect();
            return match sub.as_slice() {
                ["mr", "merge" | "accept"] if !can_merge => Some(What::Merge),
                ["repo" | "release" | "variable", "delete"] => Some(What::Delete),
                _ => None,
            };
        }
        "rm" | "rmdir" | "unlink" | "shred" | "del" | "erase" | "rd" | "remove-item" | "ri" => return deletes(args, cwd).then_some(What::Delete),
        "find" if has(args, &["-delete"]) || args.windows(2).any(|w| w[0].starts_with("-exec") && ["rm", "/bin/rm", "/usr/bin/rm"].contains(&w[1].as_str())) => {
            let roots: Vec<String> = args.iter().take_while(|a| !a.starts_with('-')).cloned().collect();
            return deletes(&roots, cwd).then_some(What::Delete);
        }
        "systemctl" | "service" | "launchctl" | "restart-service" | "stop-service" | "schtasks" => {
            let acts = args.iter().any(|a| ["restart", "stop", "reload", "kill", "disable", "mask", "kickstart", "bootout", "unload", "try-restart", "/end", "/delete"].contains(&a.to_ascii_lowercase().as_str()))
                || name.ends_with("-service");
            let power = has(args, &["reboot", "poweroff", "halt", "suspend", "hibernate", "kexec"]);
            return (power || acts && lower.contains("hangar")).then_some(What::Restart);
        }
        "reboot" | "shutdown" | "poweroff" | "halt" | "restart-computer" | "stop-computer" => return Some(What::Restart),
        "pkill" | "killall" | "taskkill" | "stop-process" if lower.contains("hangar") => return Some(What::Restart),
        "fuser" if short(args, 'k') && lower.contains("8765") => return Some(What::Restart),
        "kill" if args.iter().filter_map(|a| a.parse::<u32>().ok()).any(is_hangar) => return Some(What::Restart),
        "hangar-launcher" | "hangar-launcher-command" if has(args, &["launch", "update", "restart"]) => return Some(What::Restart),
        "curl" | "wget" | "http" | "xh" | "invoke-webrequest" | "invoke-restmethod" | "iwr" | "irm" => {
            if lower.contains("/api/atualizacao/iniciar") || lower.contains("/api/atualizacao/reiniciar") { return Some(What::Restart); }
            if lower.contains("/api/night") { return Some(What::Mode); }
            return None;
        }
        "hyprctl" if has(args, &["dispatch"]) => return Some(What::Window),
        "gio" if args.first().is_some_and(|a| a == "open") => return Some(What::Window),
        _ => {}
    }
    if args.iter().chain(std::iter::once(&name.to_owned())).any(|t| t == "eas" || t == "eas-cli" || t.starts_with("eas-cli@"))
        && has(args, &["build", "submit"]) && ["eas", "eas-cli", "npx", "bunx", "pnpm", "yarn", "npm", "bun"].contains(&name) {
        return Some(What::Eas);
    }
    const WINDOWS: &[&str] = &["xdg-open", "open", "start", "start-process", "saps", "explorer", "notepad", "kitty", "alacritty", "foot", "wezterm",
        "ghostty", "konsole", "gnome-terminal", "xterm", "firefox", "chromium", "google-chrome", "google-chrome-stable", "brave", "msedge",
        "dolphin", "nautilus", "code", "hangar-desktop", "hangar-native"];
    // Sem janela: navegador `--headless` e o controle remoto do kitty.
    let windowless = args.iter().any(|a| a.starts_with("--headless") || a == "--version" || a == "--help") || args.first().is_some_and(|a| a.starts_with(['+', '@']));
    (WINDOWS.contains(&name) && !windowless).then_some(What::Window)
}

/// O PID é do servidor ou do lançador do Hangar. Só no Linux dá para saber sem abrir outro processo.
fn is_hangar(pid: u32) -> bool {
    std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|line| {
        let program = String::from_utf8_lossy(line.split(|b| *b == 0).next().unwrap_or_default()).into_owned();
        program.contains("hangar-server") || program.contains("hangar-launcher")
    })
}

fn git(args: &[String], cwd: Option<&Path>, can_merge: bool) -> Option<What> {
    let (mut rest, mut dir) = (args, cwd.map(Path::to_path_buf));
    while let Some(first) = rest.first() {
        match first.as_str() {
            "-C" => { dir = rest.get(1).and_then(|d| resolve(d, dir.as_deref())); rest = rest.get(2..).unwrap_or_default(); }
            "-c" => rest = rest.get(2..).unwrap_or_default(),
            option if option.starts_with('-') => rest = &rest[1..],
            _ => break,
        }
    }
    let (sub, args) = rest.split_first()?;
    let second = args.iter().find(|a| !a.starts_with('-')).map(String::as_str);
    match sub.as_str() {
        "push" => {
            let refs: Vec<&str> = args.iter().map(String::as_str).filter(|a| !a.starts_with('-')).skip(1).collect();
            if short(args, 'f') || args.iter().any(|a| a.starts_with("--force")) || refs.iter().any(|r| r.starts_with('+')) { return Some(What::ForcePush); }
            if short(args, 'd') || has(args, &["--delete", "--mirror", "--prune"]) || refs.iter().any(|r| r.starts_with(':')) { return Some(What::Delete); }
            if can_merge { return None; }
            let target = |r: &str| r.rsplit(':').next().unwrap_or(r).trim_start_matches("refs/heads/").to_owned();
            let current = || dir.as_deref().and_then(|d| output(d, &["symbolic-ref", "--short", "HEAD"]));
            let targets: Vec<String> = if refs.is_empty() { current().into_iter().collect() }
                else { refs.iter().filter_map(|r| if *r == "HEAD" { current() } else { Some(target(r)) }).collect() };
            targets.iter().any(|t| PROTECTED.contains(&t.as_str())).then_some(What::Merge)
        }
        "branch" | "tag" => (short(args, 'd') || short(args, 'D') || has(args, &["--delete"])).then_some(What::Delete),
        "reset" => has(args, &["--hard"]).then_some(What::Delete),
        "clean" => (short(args, 'f') || has(args, &["--force"])).then_some(What::Delete),
        "stash" => matches!(second, Some("drop" | "clear")).then_some(What::Delete),
        "worktree" => matches!(second, Some("remove" | "prune")).then_some(What::Delete),
        "update-ref" => short(args, 'd').then_some(What::Delete),
        // O arquivo volta pelo git enquanto a branch o tiver; o que ainda não foi gravado, não.
        "rm" => short(args, 'f').then_some(What::Delete),
        _ => None,
    }
}

fn gh(args: &[String], lower: &str, can_merge: bool) -> Option<What> {
    let sub: Vec<&str> = args.iter().map(String::as_str).filter(|a| !a.starts_with('-')).take(2).collect();
    match sub.as_slice() {
        ["pr", "merge"] => (!can_merge).then_some(What::Merge),
        ["pr", "close"] => (short(args, 'd') || has(args, &["--delete-branch"])).then_some(What::Delete),
        ["repo" | "release" | "secret" | "variable" | "cache" | "gist" | "label" | "issue", "delete" | "delete-asset"] => Some(What::Delete),
        ["api", ..] => {
            let method = args.windows(2).find(|w| w[0] == "-X" || w[0] == "--method").map(|w| w[1].to_ascii_uppercase())
                .or_else(|| args.iter().find_map(|a| a.strip_prefix("-X").or_else(|| a.strip_prefix("--method="))).map(str::to_ascii_uppercase));
            if method.as_deref() == Some("DELETE") { return Some(What::Delete); }
            let merges = ["/merge", "/merges", "mergepullrequest", "enablepullrequestautomerge", "enqueuepullrequest"].iter().any(|m| lower.contains(m));
            (merges && !can_merge && (method.is_some_and(|m| m != "GET") || lower.contains("graphql"))).then_some(What::Merge)
        }
        _ => None,
    }
}

/// Algum caminho não é temporário nem volta pelo git. Sem caminho à vista (variável, curinga fora do temporário), barra.
fn deletes(args: &[String], cwd: Option<&Path>) -> bool {
    let mut paths = args.iter().filter(|a| !a.starts_with('-')).peekable();
    paths.peek().is_none() && !args.is_empty() || paths.any(|path| !disposable(path, cwd))
}

fn disposable(text: &str, cwd: Option<&Path>) -> bool {
    let expanded = ["${TMPDIR}", "$TMPDIR"].iter().find_map(|var| text.strip_prefix(var))
        .map(|rest| format!("{}{rest}", std::env::temp_dir().display()));
    let Some(path) = resolve(expanded.as_deref().unwrap_or(text), cwd) else { return false };
    let temporary = |path: &Path| {
        let own = std::env::temp_dir();
        [own.as_path(), Path::new("/tmp"), Path::new("/var/tmp"), Path::new("/dev/shm")].iter()
            .any(|root| path.starts_with(root) && path != *root || std::fs::canonicalize(root).is_ok_and(|real| path.starts_with(&real) && path != real))
    };
    // Um link dentro do temporário pode apontar para fora dele.
    if temporary(&path) { return std::fs::canonicalize(&path).map_or(true, |real| temporary(&real)); }
    if text.contains(['*', '?', '[', '{']) { return false; }
    comes_back(&path)
}

/// Versionado, sem mudança nem arquivo fora do git dentro dele: `git checkout` devolve inteiro.
fn comes_back(path: &Path) -> bool {
    let Some(dir) = path.parent().filter(|dir| dir.is_dir()) else { return false };
    if path.join(".git").exists() || path.file_name().is_some_and(|n| n == ".git") { return false; }
    let shown = path.to_string_lossy();
    output(dir, &["--literal-pathspecs", "ls-files", "--error-unmatch", "--", &shown]).is_some_and(|tracked| !tracked.is_empty())
        && output(dir, &["--literal-pathspecs", "status", "--porcelain", "--ignored", "--", &shown]).is_some_and(|dirty| dirty.is_empty())
}

fn output(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().ok().filter(|out| out.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// O caminho absoluto sem `.` nem `..`; `None` quando só o shell sabe (variável, substituição, `~outro`).
fn resolve(text: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    if text.contains(['$', '`', '%']) { return None; }
    let raw = match text.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => std::env::home_dir()?.join(rest.trim_start_matches(['/', '\\'])),
        Some(_) => return None,
        None => PathBuf::from(text),
    };
    let full = if raw.is_absolute() { raw } else { cwd?.join(raw) };
    let mut out = PathBuf::new();
    for part in full.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => { out.pop(); }
            part => out.push(part),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn seen(text: &str, can_merge: bool) -> Option<What> { command(text, None, can_merge, 0).map(|(what, _)| what) }

    #[test]
    fn what_waits_for_the_owner_is_refused() {
        for (text, what) in [
            ("gh pr merge 7 --squash", What::Merge), ("gh api -X PUT repos/a/b/pulls/7/merge", What::Merge), ("git push origin HEAD:main", What::Merge),
            ("git push --force-with-lease", What::ForcePush), ("git push -f origin x", What::ForcePush), ("git push origin +x", What::ForcePush),
            ("git push origin :velha", What::Delete), ("git branch -D velha", What::Delete), ("git -C /srv reset --hard", What::Delete),
            ("git clean -xdf", What::Delete), ("rm -rf ~/projeto", What::Delete), ("rm -rf $ALVO", What::Delete), ("bash -c 'rm -rf /srv/x'", What::Delete),
            ("ls | xargs rm -rf", What::Delete), ("find /srv -name x -delete", What::Delete), ("npx eas-cli build -p ios", What::Eas), ("eas submit", What::Eas),
            ("systemctl --user restart hangar", What::Restart), ("sudo reboot", What::Restart), ("pkill -f hangar-server", What::Restart),
            ("curl -X POST http://127.0.0.1:8765/api/atualizacao/iniciar", What::Restart), ("curl -X POST http://127.0.0.1:8765/api/night/stop", What::Mode),
            ("xdg-open https://exemplo.com", What::Window), ("kitty", What::Window),
        ] { assert_eq!(seen(text, false), Some(what), "{text}"); }
    }

    #[test]
    fn everyday_work_goes_through() {
        for text in ["git push -u origin feat/x", "gh pr create --fill", "gh pr checks 7 --watch", "gh pr view 7", "rm -rf /tmp/rascunho", "rm -f /tmp/a/*.log",
            "git commit -m 'remove rm -rf'", "eas build:list", "systemctl --user status hangar", "systemctl --user restart outro", "chromium --headless --dump-dom x",
            "cargo check", "git stash list", "git worktree list", "grep -rn 'gh pr merge' docs"] {
            assert_eq!(seen(text, false), None, "{text}");
        }
    }

    #[test]
    fn a_released_session_merges_but_still_never_forces_or_deletes() {
        assert_eq!(seen("gh pr merge 7", true), None);
        assert_eq!(seen("git push origin main", true), None);
        assert_eq!(seen("git push --force origin main", true), Some(What::ForcePush));
        assert_eq!(seen("git branch -D x", true), Some(What::Delete));
    }

    #[test]
    fn a_path_leaving_the_temporary_folder_is_not_temporary() {
        assert_eq!(seen("rm -rf /tmp/../srv/dados", false), Some(What::Delete));
        assert_eq!(seen("rm -rf /tmp", false), Some(What::Delete));
        assert_eq!(seen("cd /srv && rm -rf dados", false), Some(What::Delete));
        assert_eq!(seen("cd /tmp/obra && rm -rf saida", false), None);
    }

    #[test]
    fn a_connector_reads_but_does_not_write_and_the_screen_is_only_looked_at() {
        let what = |tool: &str| classify(tool, &json!({}), None, true).map(|(what, _)| what);
        assert_eq!(what("mcp__claude_ai_Slack__slack_send_message"), Some(What::Message));
        assert_eq!(what("mcp__claude_ai_Slack__slack_read_channel"), None);
        assert_eq!(what("mcp__hangar-computer-control__objetivo"), Some(What::Window));
        assert_eq!(what("mcp__hangar-computer-control__ver_tela"), None);
        assert_eq!(what("mcp__outro__send"), None);
    }
}
