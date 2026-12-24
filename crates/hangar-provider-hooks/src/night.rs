//! Modo noite na guarda: a ação que só o dono libera é barrada e anotada para o relatório da volta. Comando dentro de um
//! arquivo de script passa: a guarda só lê o que o agente digitou.
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use hangar_night::Reading;
use serde_json::Value;

use super::{DIR_CHANGERS, SHELLS, head, inline_script, is_shell, pieces, program, segments, shell_script, tokens};

/// Os conectores ligados direto na conta do Claude e o controle da tela, que não passam pelo MCP do Hangar.
const CONNECTORS: &str = "mcp__claude_ai_";
const SCREEN: &str = "mcp__hangar-computer-control__";
const PROTECTED: &[&str] = &["main", "master", "develop"];

/// Opções que levam o valor na palavra seguinte, que não é o programa nem o subcomando.
const SUDO_VALUES: &[&str] = &["-u", "--user", "-g", "--group", "-p", "--prompt", "-h", "--host", "-D", "--chdir", "-C", "-R", "-T", "-U"];
const XARGS_VALUES: &[&str] = &["-I", "-d", "--delimiter", "-a", "--arg-file", "-E", "-n", "--max-args", "-P", "--max-procs", "-L", "-s", "--max-chars"];
const SSH_VALUES: &[&str] = &["-b", "-B", "-c", "-D", "-E", "-e", "-F", "-I", "-i", "-J", "-L", "-l", "-m", "-O", "-o", "-p", "-P", "-Q", "-R", "-S", "-W", "-w"];
const REPO_VALUES: &[&str] = &["-R", "--repo", "--hostname", "-g", "--group"];
const PUSH_VALUES: &[&str] = &["-o", "--push-option", "--repo", "--receive-pack", "--exec"];
const REMOVERS: &[&str] = &["rm", "/bin/rm", "/usr/bin/rm"];
const DELETERS: &[&str] = &["rm", "rmdir", "unlink", "shred", "del", "erase", "rd", "remove-item", "ri"];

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
    // Ler e buscar passam pela guarda comum a toda hora e nunca são barrados aqui: nem o estado se lê.
    if !["Bash", "PowerShell"].contains(&tool) && !watches(tool) { return None; }
    let context = hangar_agent_hooks::Context::from_process();
    let (key, name) = (context.session_key(), context.var("CP_SESSION_NAME"));
    if key.is_none() && name.is_none() { return None; }
    let home = context.home.as_ref()?;
    let now = super::timestamp();
    let found = match hangar_night::read(home) {
        Reading::Off => return None,
        Reading::Unreadable => None,
        Reading::On(night) => { let who = hangar_night::member(&night, key, name, now)?; Some((night, who)) }
    };
    let can_merge = found.as_ref().is_some_and(|(_, (_, member))| member.can_merge);
    // No Windows só estes rodam a tool `Bash` no Git Bash; a do Codex é PowerShell.
    let git_bash = cfg!(windows) && tool == "Bash" && matches!(context.var("CP_PROVIDER"), Some("claude" | "kimi"));
    let (what, (detail, target)) = classify(tool, input, cwd, can_merge, git_bash)?;
    let Some((night, who)) = found else {
        return Some(format!("MODO NOITE: o estado do modo está ilegível, então a ação fica barrada ({}).", what.why()));
    };
    let noted = hangar_night::block(home, &night, who, what.key(), &detail, target.as_deref(), now);
    Some(hangar_night::refusal(&format!("MODO NOITE: {}", what.why()), noted))
}

/// O comando para o relatório e, quando a ação é numa coisa só, o nome dela.
type Said = (String, Option<String>);

fn classify(tool: &str, input: &Value, cwd: Option<&str>, can_merge: bool, git_bash: bool) -> Option<(What, Said)> {
    if let Some(action) = tool.strip_prefix(SCREEN) {
        return (!["ver_tela", "estado"].contains(&action)).then(|| (What::Window, (action.to_owned(), None)));
    }
    if tool.starts_with(CONNECTORS) {
        let action = tool.rsplit("__").next().unwrap_or(tool);
        const READS: &[&str] = &["get", "list", "search", "read", "fetch", "find", "query", "describe", "guide", "view", "check", "lookup",
            "download", "info", "suggest"];
        // Vencem a palavra de leitura, que pode ser o objeto: `create-view`.
        const WRITES: &[&str] = &["create", "update", "delete", "remove", "add", "edit", "move", "send", "set", "write", "replace", "save", "upload",
            "duplicate", "publish"];
        let words = action_words(action);
        let any = |wanted: &[&str]| words.split(['_', '-']).any(|word| wanted.contains(&word));
        return (any(WRITES) || !any(READS)).then(|| (What::Message, (action.to_owned(), None)));
    }
    let text = input["command"].as_str()?;
    // No PowerShell `\` só separa pasta: lido como escape, `"C:\obra\"; …` esconderia o resto.
    let text = if tool == "PowerShell" { text.replace('\\', "/") } else { text.to_owned() };
    // Com outro shell ou outra máquina no meio, o `/tmp` de cada parte pode ser outro.
    let elsewhere = text.to_ascii_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).any(|word| ["ssh", "pwsh", "powershell", "cmd"].contains(&word));
    commands(&text, cwd.map(PathBuf::from), can_merge, 0, git_bash && !elsewhere)
}

/// `getJiraIssue` vira `get_jira_issue`.
fn action_words(action: &str) -> String {
    let (mut out, mut after_lower) = (String::new(), false);
    for c in action.chars() {
        if after_lower && c.is_uppercase() { out.push('_'); }
        after_lower = c.is_lowercase();
        out.extend(c.to_lowercase());
    }
    out
}

/// O comando sem o que não é comando e confunde `pieces` e `tokens`: comentário, redirecionamento e corpo de heredoc
/// (salvo o que um shell roda). `<<` sem a linha que o fecha é conta (`$((1<<4))`) e não esconde o resto.
fn plain(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    // O que falta fechar: `"` ou `)`. Um `$(` dentro de aspas volta a ser comando.
    let mut open: Vec<char> = Vec::new();
    let mut heredocs: Vec<(String, bool, bool)> = Vec::new();
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        i += 1;
        let next = chars.get(i).copied();
        let quoted = open.last() == Some(&'"');
        match c {
            // `pieces` não conhece `\"`: a mesma aspa, entre aspas simples.
            '\\' if quoted && next == Some('"') => { out.push_str("\"'\"'\""); i += 1; }
            '\\' if next == Some('\n') => { out.push(' '); i += 1; }
            '\\' => { out.push(c); out.extend(next); i += 1; }
            '"' if quoted => { open.pop(); out.push(c); }
            '$' if next == Some('(') => { open.push(')'); out.push_str("$("); i += 1; }
            _ if quoted => out.push(c),
            '"' => { open.push(c); out.push(c); }
            '\'' => {
                let end = chars[i..].iter().position(|c| *c == '\'').map_or(chars.len(), |n| i + n + 1);
                out.push(c);
                out.extend(&chars[i..end]);
                i = end;
            }
            '(' => { open.push(')'); out.push(c); }
            ')' => { open.pop(); out.push(c); }
            '#' if out.chars().last().is_none_or(|before| before.is_whitespace() || ";|&(`".contains(before)) => {
                while chars.get(i).is_some_and(|c| *c != '\n') { i += 1; }
            }
            '<' if next == Some('<') && chars.get(i + 1) != Some(&'<') => {
                let indented = chars.get(i + 1) == Some(&'-');
                let (word, end) = shell_word(&chars, i + 1 + usize::from(indented));
                let runs = segments(&out).last().is_some_and(|segment| feeds_shell(segment));
                if !word.is_empty() { heredocs.push((word, indented, runs)); }
                out.push(' ');
                i = end;
            }
            '&' if next == Some('>') => {}
            // O texto do `<<<` é o script quando quem o recebe é um shell.
            '<' if next == Some('<') && segments(&out).last().is_some_and(|segment| feeds_shell(segment)) => {
                let (script, end) = shell_word(&chars, i + 2);
                out.push('\n');
                out.push_str(&plain(&script));
                out.push('\n');
                i = end;
            }
            '<' | '>' => {
                while chars.get(i).is_some_and(|c| "<>|&".contains(*c)) { i += 1; }
                // `<(…)` é comando.
                if chars.get(i) != Some(&'(') { i = shell_word(&chars, i).1; }
                // O número do `2>`.
                let kept = out.trim_end_matches(|c: char| c.is_ascii_digit()).len();
                if out[..kept].ends_with(char::is_whitespace) { out.truncate(kept); }
                out.push(' ');
            }
            '\n' => {
                out.push(c);
                for (word, indented, runs) in heredocs.drain(..) {
                    if !runs { i += heredoc_len(&chars[i..], &word, indented).unwrap_or(0); }
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// A palavra que começa em `i`, sem as aspas, e onde ela acaba.
fn shell_word(chars: &[char], mut i: usize) -> (String, usize) {
    while chars.get(i).is_some_and(|c| [' ', '\t'].contains(c)) { i += 1; }
    let (mut word, mut quote) = (String::new(), None::<char>);
    while let Some(&c) = chars.get(i) {
        match quote {
            Some(q) if q == c => quote = None,
            None if c == '\'' || c == '"' => quote = Some(c),
            None if c.is_whitespace() || ";|&()<>`".contains(c) => break,
            _ if c == '\\' && quote != Some('\'') => { i += 1; word.extend(chars.get(i)); }
            _ => word.push(c),
        }
        i += 1;
    }
    (word, i)
}

/// O tamanho do corpo do heredoc com a linha que o fecha; `None` sem ela.
fn heredoc_len(body: &[char], word: &str, indented: bool) -> Option<usize> {
    let mut len = 0;
    for line in body.split(|c| *c == '\n') {
        len += line.len();
        if line.iter().skip_while(|c| indented && **c == '\t').copied().eq(word.chars()) { return Some(len); }
        len += 1;
    }
    None
}

/// `git_bash`: ali `/tmp` é a pasta temporária do usuário; no PowerShell e no `cmd`, `C:\tmp`.
fn commands(text: &str, mut cwd: Option<PathBuf>, can_merge: bool, depth: u8, git_bash: bool) -> Option<(What, Said)> {
    let text = plain(text);
    // A pasta de fora de cada subshell aberto: o `cd` de dentro não sai dele.
    let mut outside = Vec::new();
    for piece in pieces(&text) {
        while outside.len() < piece.level { outside.push(cwd.clone()); }
        while outside.len() > piece.level { cwd = outside.pop().flatten(); }
        let mut words = words(&piece.text);
        if git_bash { words.iter_mut().for_each(user_temp); }
        if let Some(found) = run(&words, &piece.text, &text, &mut cwd, can_merge, depth, git_bash) { return Some(found); }
    }
    None
}

fn user_temp(word: &mut String) {
    let Some(rest) = word.strip_prefix("/tmp").filter(|rest| rest.is_empty() || rest.starts_with('/')) else { return };
    let folder = std::env::temp_dir().to_string_lossy().replace('\\', "/");
    // A palavra pode ser um script lido de novo: a aspa do nome do usuário esconderia o resto dele.
    if !folder.contains('\'') { *word = format!("{folder}{rest}"); }
}

/// Um comando simples, já em palavras. `whole` é o texto inteiro de onde ele veio.
fn run(words: &[String], segment: &str, whole: &str, cwd: &mut Option<PathBuf>, can_merge: bool, depth: u8, git_bash: bool) -> Option<(What, Said)> {
    let (name, args) = head(program_words(words));
    let name = name.to_ascii_lowercase();
    if name.is_empty() { return None; }
    if DIR_CHANGERS.contains(&name.as_str()) {
        *cwd = destination(&name, args, cwd.as_deref());
        return None;
    }
    if depth < 3 {
        let script = match name.as_str() {
            // Os caminhos vêm da entrada: a pasta daqui não vale.
            "xargs" => return run(after_options(args, XARGS_VALUES), segment, whole, &mut None, can_merge, depth + 1, git_bash),
            "ssh" => remote(args),
            shell if SHELLS.contains(&shell) => inline_script(shell, args),
            // PowerShell e `cmd` recebem o comando sem aspas, no resto da linha.
            shell if is_shell(shell) => shell_script(segment),
            _ => None,
        };
        if let Some(script) = script {
            let place = if name == "ssh" { None } else { cwd.clone() };
            return commands(&script, place, can_merge, depth + 1, git_bash);
        }
    }
    if name == "find" && depth < 3 {
        for at in args.iter().enumerate().filter(|(_, a)| ["-exec", "-execdir", "-ok", "-okdir"].contains(&a.as_str())).map(|(at, _)| at) {
            let program = &args[at + 1..];
            let program = &program[..program.iter().position(|a| a == ";" || a == "+").unwrap_or(program.len())];
            // No `rm` direto, a pasta de partida diz se o que some é temporário.
            if program.first().is_some_and(|first| REMOVERS.contains(&first.as_str())) { continue; }
            if let Some(found) = run(program, segment, whole, &mut None, can_merge, depth + 1, git_bash) { return Some(found); }
        }
    }
    let what = judge(&name, args, segment, whole, cwd.as_deref(), can_merge)?;
    let detail = std::iter::once(name.as_str()).chain(args.iter().map(String::as_str)).collect::<Vec<_>>().join(" ");
    Some((what, (detail, target(what, &name, args, cwd.as_deref()))))
}

/// O arquivo ou a branch apagada, ou a branch protegida do push; `None` com mais de um. Sai daqui porque o detalhe já
/// perdeu as aspas, e um caminho com espaço viraria vários.
fn target(what: What, name: &str, args: &[String], cwd: Option<&Path>) -> Option<String> {
    let only = |args: &[String]| {
        let mut names = args.iter().filter(|a| !a.starts_with('-'));
        names.next().filter(|_| names.next().is_none()).cloned()
    };
    let found = if name == "git" {
        let (rest, dir) = git_place(args, cwd);
        let (sub, args) = rest.split_first()?;
        match (what, sub.as_str()) {
            (What::Delete, "branch") => only(args)?,
            (What::Merge, "push") => {
                let names = push_names(args);
                // O remoto e no máximo uma branch.
                if names.len() > 2 || has(args, &["--all", "--branches"]) { return None; }
                push_targets(&names, dir.as_deref())?.into_iter().find(|branch| PROTECTED.contains(&branch.as_str()))?
            }
            _ => return None,
        }
    } else if what == What::Delete && DELETERS.contains(&name) {
        // Sem a pasta, "Apagar *" não diz o que some.
        only(args)?.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().filter(|last| !last.contains(['*', '?', '[']) && !["", ".", ".."].contains(last))?.to_owned()
    } else { return None };
    Some(found)
}

/// As palavras sem a chave que fecha o bloco.
fn words(segment: &str) -> Vec<String> { tokens(segment).into_iter().filter(|word| word != "}").collect() }

/// O que vem depois das opções e dos valores separados delas; `--` as encerra.
fn after_options<'a>(mut args: &'a [String], valued: &[&str]) -> &'a [String] {
    while let Some(first) = args.first().filter(|a| a.starts_with('-') && a.len() > 1) {
        let taken = if valued.contains(&first.as_str()) { 2 } else { 1 };
        args = args.get(taken..).unwrap_or_default();
        if first == "--" { break; }
    }
    args
}

/// As duas primeiras palavras que não são opção nem valor de opção.
fn subcommand<'a>(mut args: &'a [String], valued: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    while let (true, [first, rest @ ..]) = (out.len() < 2, after_options(args, valued)) {
        out.push(first.as_str());
        args = rest;
    }
    out
}

/// O comando sem as palavras do shell (`do`, `then`) nem os envelopes com valor nas opções: `head` os tomaria por programa.
fn program_words(mut words: &[String]) -> &[String] {
    while let Some((first, rest)) = words.split_first() {
        let valued: &[&str] = match first.rsplit('/').next().unwrap_or_default() {
            "do" | "then" | "else" | "elif" | "if" | "while" | "until" | "!" | "{" => &[],
            // Só pergunta onde o programa está.
            "command" if rest.first().is_some_and(|a| a == "-v" || a == "-V") => return &[],
            "nohup" | "setsid" | "time" | "command" | "exec" | "builtin" | "nice" | "rtk" | "proxy" => &[],
            "sudo" | "doas" => SUDO_VALUES,
            "env" => &["-u", "--unset", "-C", "--chdir"],
            "timeout" => &["-s", "--signal", "-k", "--kill-after"],
            _ if first.contains('=') && !first.starts_with('-') => &[],
            number if number.trim_end_matches(['s', 'm', 'h', 'd']).parse::<f32>().is_ok() => &[],
            _ => return words,
        };
        words = after_options(rest, valued);
    }
    words
}

/// A pasta depois do `cd`. `None` quando não dá para saber: pilha, `cd -`, nenhum destino ou mais de um.
fn destination(name: &str, args: &[String], cwd: Option<&Path>) -> Option<PathBuf> {
    let mut targets = args.iter().filter(|a| *a == "-" || !a.starts_with('-'));
    let target = targets.next().filter(|t| !name.starts_with("pop") && !t.starts_with(['-', '+']))?;
    if targets.next().is_some() { return None; }
    resolve(target, cwd)
}

/// O comando do outro lado, como o shell de lá o recebe: os argumentos juntos. `None`: o `ssh` só abre a conexão.
fn remote(args: &[String]) -> Option<String> {
    let (_host, rest) = after_options(args, SSH_VALUES).split_first()?;
    Some(after_options(rest, SSH_VALUES).join(" ")).filter(|script| !script.is_empty())
}

/// Shell daqui ou do outro lado do `ssh`: o heredoc é o script dele.
fn feeds_shell(segment: &str) -> bool {
    let words = words(segment);
    let (name, args) = head(program_words(&words));
    is_shell(name) || name == "ssh" && remote(args).is_none_or(|script| is_shell(&program(&script)))
}

fn has(args: &[String], wanted: &[&str]) -> bool { args.iter().any(|a| wanted.contains(&a.as_str())) }

/// Letra numa opção curta, sozinha ou junta com outras: `-xdf` tem `f`.
fn short(args: &[String], letter: char) -> bool {
    args.iter().any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains(letter))
}

/// O que o programa faz que espera o dono; `None` passa.
fn judge(name: &str, args: &[String], segment: &str, whole: &str, cwd: Option<&Path>, can_merge: bool) -> Option<What> {
    let lower = segment.to_ascii_lowercase();
    match name {
        "git" => return git(args, cwd, can_merge),
        "gh" => return gh(args, &lower, can_merge),
        "glab" => {
            return match subcommand(args, REPO_VALUES).as_slice() {
                ["mr", "merge" | "accept"] if !can_merge => Some(What::Merge),
                ["repo" | "release" | "variable" | "mr", "delete"] => Some(What::Delete),
                ["api", ..] => api(args, &lower, can_merge),
                _ => None,
            };
        }
        deleter if DELETERS.contains(&deleter) => return deletes(args, cwd).then_some(What::Delete),
        "find" if has(args, &["-delete"]) || args.windows(2).any(|w| (w[0].starts_with("-exec") || w[0].starts_with("-ok")) && REMOVERS.contains(&w[1].as_str())) => {
            let mut roots: Vec<String> = args.iter().skip_while(|a| ["-H", "-L", "-P"].contains(&a.as_str()) || a.starts_with("-O"))
                .take_while(|a| !a.starts_with(['-', '(', '!'])).cloned().collect();
            if roots.is_empty() { roots.push(".".to_owned()); }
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
        // `-0` só pergunta se o processo vive.
        "kill" | "stop-process" if !has(args, &["-0", "-l", "-L"]) => {
            let targets: Vec<&String> = after_options(args, &["-s", "-n", "--signal"]).iter().filter(|a| !a.starts_with('-')).collect();
            // `$!` e `%1` são do próprio comando; outro alvo sem número (`$(lsof …)`, variável, entrada) só o texto inteiro diz qual é.
            let known = !targets.is_empty() && targets.iter().all(|t| t.parse::<u32>().is_ok() || *t == "$!" || t.starts_with('%'));
            return (targets.iter().filter_map(|t| t.parse().ok()).any(is_hangar) || !known && cites_server(whole)).then_some(What::Restart);
        }
        "hangar-send" => return hangar_send(args),
        "hangar-preview" if subcommand(args, &["--sessao", "--aba"]).first() == Some(&"open") => return Some(What::Window),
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

/// O texto cita a porta ou o processo do Hangar; o caminho de uma worktree em `~/.hangar` e o crate de um `cargo -p` não contam.
fn cites_server(text: &str) -> bool {
    static CRATE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static SERVER: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let text = CRATE.get_or_init(|| regex::Regex::new(r"(?:-p|--package|--bin)[ =]hangar-[\w-]+").unwrap()).replace_all(text, "");
    SERVER.get_or_init(|| regex::Regex::new(r"(?i)\b8765\b|hangar-(?:server|launcher)(?:[^\w./]|$)|(?:^|[^\w./-])hangar(?:[^\w/-]|$)").unwrap())
        .is_match(&text)
}

/// Os comandos iguais às tools que o servidor barra (`owner_only_tool`); recado, grupo, filha e leitura passam.
fn hangar_send(args: &[String]) -> Option<What> {
    let (option, rest) = args.split_first()?;
    match option.as_str() {
        "--webhooks" => {
            let action = rest.iter().find(|a| *a != "--json").map_or("list", String::as_str);
            (!["list", "requests", "pause"].contains(&action)).then_some(What::Message)
        }
        "--pedir-par" => Some(What::Message),
        "--continuar-em" => Some(What::Restart),
        // A mesma rota muda só a pasta quando o corpo não cita máquina.
        "--api" => matches!(rest, [_, path, body, ..] if path.ends_with("/move") && body.contains("\"machine\"")).then_some(What::Restart),
        _ => None,
    }
}

/// O PID é do servidor ou do lançador do Hangar. Só no Linux dá para saber sem abrir outro processo.
fn is_hangar(pid: u32) -> bool {
    std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|line| {
        let program = String::from_utf8_lossy(line.split(|b| *b == 0).next().unwrap_or_default()).into_owned();
        program.contains("hangar-server") || program.contains("hangar-launcher")
    })
}

/// O subcomando em diante e a pasta em que ele roda.
fn git_place<'a>(args: &'a [String], cwd: Option<&Path>) -> (&'a [String], Option<PathBuf>) {
    let (mut rest, mut dir) = (args, cwd.map(Path::to_path_buf));
    while let Some(first) = rest.first() {
        match first.as_str() {
            "-C" => { dir = rest.get(1).and_then(|d| resolve(d, dir.as_deref())); rest = rest.get(2..).unwrap_or_default(); }
            "-c" | "--git-dir" | "--work-tree" => rest = rest.get(2..).unwrap_or_default(),
            option if option.starts_with('-') => rest = &rest[1..],
            _ => break,
        }
    }
    (rest, dir)
}

/// O remoto e as referências do `git push`, sem as opções.
fn push_names(args: &[String]) -> Vec<&str> {
    let (mut left, mut names) = (args, Vec::new());
    while let [name, rest @ ..] = after_options(left, PUSH_VALUES) { names.push(name.as_str()); left = rest; }
    names
}

/// As branches que o push atualiza; `None` quando a atual não se lê.
fn push_targets(names: &[&str], dir: Option<&Path>) -> Option<Vec<String>> {
    let refs = names.get(1..).unwrap_or_default();
    let target = |r: &str| branch_name(r.rsplit(':').next().unwrap_or(r)).to_owned();
    let ask = |question: &[&str]| dir.and_then(|d| output(d, question));
    let current = || ask(&["symbolic-ref", "--short", "HEAD"]);
    if refs.is_empty() {
        // A branch de tarefa pode estar configurada para publicar na protegida.
        let upstream = ask(&["rev-parse", "--abbrev-ref", "@{push}"]).and_then(|full| full.split_once('/').map(|(_, branch)| branch.to_owned()));
        return current().map(|branch| std::iter::once(branch).chain(upstream).collect());
    }
    refs.iter().map(|r| if ["HEAD", "@"].contains(r) { current() } else { Some(target(r)) }).collect()
}

fn git(args: &[String], cwd: Option<&Path>, can_merge: bool) -> Option<What> {
    let (rest, dir) = git_place(args, cwd);
    let (sub, args) = rest.split_first()?;
    let second = args.iter().find(|a| !a.starts_with('-')).map(String::as_str);
    match sub.as_str() {
        "push" => {
            let names = push_names(args);
            let refs = names.get(1..).unwrap_or_default();
            if short(args, 'f') || args.iter().any(|a| a.starts_with("--force")) || refs.iter().any(|r| r.starts_with('+')) { return Some(What::ForcePush); }
            if short(args, 'd') || has(args, &["--delete", "--mirror", "--prune"]) || refs.iter().any(|r| r.starts_with(':')) { return Some(What::Delete); }
            if can_merge { return None; }
            if has(args, &["--all", "--branches"]) { return Some(What::Merge); }
            // Branch atual ilegível pode ser a protegida, e o curinga a inclui.
            push_targets(&names, dir.as_deref()).is_none_or(|targets| targets.iter().any(|t| PROTECTED.contains(&t.as_str()) || t.contains('*'))).then_some(What::Merge)
        }
        "branch" | "tag" => (short(args, 'd') || short(args, 'D') || has(args, &["--delete"])).then_some(What::Delete),
        "reset" => has(args, &["--hard"]).then_some(What::Delete),
        "restore" => (!(short(args, 'S') || has(args, &["--staged"])) || short(args, 'W') || has(args, &["--worktree"])).then_some(What::Delete),
        "checkout" => checkout_discards(args, dir.as_deref()).then_some(What::Delete),
        "switch" => (short(args, 'f') || has(args, &["--force", "--discard-changes"])).then_some(What::Delete),
        "clean" => ((short(args, 'f') || has(args, &["--force"])) && !short(args, 'n') && !has(args, &["--dry-run"])).then_some(What::Delete),
        "stash" => matches!(second, Some("drop" | "clear")).then_some(What::Delete),
        "worktree" => matches!(second, Some("remove" | "prune")).then_some(What::Delete),
        "update-ref" => short(args, 'd').then_some(What::Delete),
        // O arquivo volta pelo git enquanto a branch o tiver; o que ainda não foi gravado, não.
        "rm" => short(args, 'f').then_some(What::Delete),
        _ => None,
    }
}

fn branch_name(full: &str) -> &str {
    let short = full.strip_prefix("refs/").unwrap_or(full);
    short.strip_prefix("heads/").unwrap_or(short)
}

/// O `git checkout` que troca arquivo, não branch.
fn checkout_discards(args: &[String], dir: Option<&Path>) -> bool {
    let everything = has(args, &[".", "./", ":/"]);
    // Escolher um lado de um arquivo em conflito é resolver a mescla.
    if has(args, &["--ours", "--theirs"]) && !everything { return false; }
    // `--` no fim só diz que o nome é de branch.
    if everything || short(args, 'f') || has(args, &["--force"]) || args.iter().rev().skip(1).any(|a| a == "--") { return true; }
    if short(args, 'b') || short(args, 'B') || has(args, &["--orphan"]) { return false; }
    let mut names = args.iter().filter(|a| !a.starts_with('-'));
    let Some(first) = names.next() else { return false };
    // Dois nomes são sempre versão e arquivo. Um só pode ser a branch com o nome de uma pasta.
    names.next().is_some() || match resolve(first, dir) {
        Some(path) => path.exists() && dir.is_none_or(|dir| output(dir, &["rev-parse", "--verify", "--quiet", first]).is_none()),
        // Pasta desconhecida: a extensão separa `lib.rs` de `feat/x` e de `v1.2`.
        None => first.rsplit('/').next().and_then(|name| name.rsplit_once('.')).is_some_and(|(_, ext)| ext.starts_with(|c: char| c.is_ascii_alphabetic())),
    }
}

fn gh(args: &[String], lower: &str, can_merge: bool) -> Option<What> {
    match subcommand(args, REPO_VALUES).as_slice() {
        ["pr", "merge"] => (!can_merge).then_some(What::Merge),
        ["pr", "close"] => (short(args, 'd') || has(args, &["--delete-branch"])).then_some(What::Delete),
        ["repo" | "release" | "secret" | "variable" | "cache" | "gist" | "label" | "issue", "delete" | "delete-asset"] => Some(What::Delete),
        ["api", ..] => api(args, lower, can_merge),
        _ => None,
    }
}

/// `gh api` e `glab api`: sem método escrito, um campo no pedido já o faz virar POST.
fn api(args: &[String], lower: &str, can_merge: bool) -> Option<What> {
    let method = args.windows(2).find(|w| w[0] == "-X" || w[0] == "--method").map(|w| w[1].as_str())
        .or_else(|| args.iter().find_map(|a| a.strip_prefix("-X").or_else(|| a.strip_prefix("--method="))))
        .map(|m| m.trim_start_matches('=').to_ascii_uppercase());
    if method.as_deref() == Some("DELETE") { return Some(What::Delete); }
    let fields = || args.iter().any(|a| ["-f", "-F", "--field", "--raw-field", "--input", "--form"].iter().any(|option| a.starts_with(option)));
    let writes = method.as_deref().map_or_else(fields, |m| m != "GET");
    // Só o endereço conta: `body=/merge` é texto de comentário.
    let routes: Vec<String> = args.iter().filter_map(|a| a.split('?').next()).filter(|a| !a.contains(['=', ' '])).map(|a| a.to_ascii_lowercase().replace("%2f", "/")).collect();
    let merge = routes.iter().any(|a| a.ends_with("/merge") || a.ends_with("/merges"));
    let moves = routes.iter().any(|a| a.split_once("/git/refs/heads/").is_some_and(|(_, branch)| PROTECTED.contains(&branch)));
    let commits = routes.iter().any(|a| a.contains("/contents/") || a.ends_with("/repository/commits") || a.contains("/repository/files/"));
    // Sem a branch escrita, o commit vai para a padrão.
    let mut branches = args.iter().filter_map(|a| a.split_once("branch=")).filter(|(before, _)| before.is_empty() || before.starts_with('-'))
        .map(|(_, branch)| branch_name(branch)).peekable();
    let publishes = commits && (branches.peek().is_none() || branches.any(|branch| PROTECTED.contains(&branch)));
    let mutation = lower.contains("graphql")
        && ["mergepullrequest", "enablepullrequestautomerge", "enqueuepullrequest", "mergerequestaccept", "createcommitonbranch", "updateref"].iter()
            .any(|m| lower.contains(m));
    (writes && (merge || moves || publishes || mutation) && !can_merge).then_some(What::Merge)
}

/// Algum caminho não é temporário nem volta pelo git. Sem caminho à vista (variável, `xargs`, curinga fora do temporário), barra.
fn deletes(args: &[String], cwd: Option<&Path>) -> bool {
    let mut paths = args.iter().filter(|a| !a.starts_with('-')).peekable();
    paths.peek().is_none() || paths.any(|path| !disposable(path, cwd))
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

    fn command(text: &str, cwd: Option<PathBuf>, can_merge: bool, depth: u8) -> Option<(What, Said)> {
        commands(text, cwd, can_merge, depth, cfg!(windows))
    }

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
            ("sudo bash -lc 'rm -rf /srv/x'", What::Delete), ("eval 'rm -rf /srv/x'", What::Delete),
            ("pwsh -NoProfile -Command Remove-Item /srv/x", What::Delete), ("cmd /c start notas.txt", What::Window),
        ] { assert_eq!(seen(text, false), Some(what), "{text}"); }
    }

    #[test]
    fn the_report_names_what_the_action_is_about_only_when_it_is_one_thing() {
        let about = |text: &str| command(text, None, false, 0).and_then(|(_, (_, target))| target);
        for (text, target) in [("rm -f '/srv/Área de trabalho/web/AGENTS.md'", "AGENTS.md"), ("rm -rf /srv/dados/", "dados"), ("git branch -D feat/velha", "feat/velha"),
            ("git -C /srv/skills push origin main --no-verify", "main"), ("git push origin HEAD:refs/heads/master", "master"),
            ("git -C /srv/skills branch -D velha", "velha"), ("rmdir /srv/dados", "dados")] {
            assert_eq!(about(text).as_deref(), Some(target), "{text}");
        }
        for text in ["rm -rf /srv/a /srv/b", "rm -rf /srv/a/*", "rm -rf /srv/a/.", "git branch -D a b", "git push origin main develop", "git reset --hard", "gh pr merge 7"] { assert_eq!(about(text), None, "{text}"); }
    }

    #[test]
    fn everyday_work_goes_through() {
        for text in ["git push -u origin feat/x", "gh pr create --fill", "gh pr checks 7 --watch", "gh pr view 7", "rm -rf /tmp/rascunho", "rm -f /tmp/a/*.log",
            "git commit -m 'remove rm -rf'", "eas build:list", "systemctl --user status hangar", "systemctl --user restart outro", "chromium --headless --dump-dom x",
            "git checkout --theirs -- a.rs", "git checkout -qb feat/y origin/main", "cargo check", "git stash list", "git worktree list", "grep -rn 'gh pr merge' docs"] {
            assert_eq!(seen(text, false), None, "{text}");
        }
    }

    #[test]
    fn a_powershell_path_ending_in_a_backslash_does_not_hide_the_next_command() {
        let found = classify("PowerShell", &json!({"command": "cd \"C:\\obra\\\"; git push --force"}), None, true, false);
        assert_eq!(found.map(|(what, _)| what), Some(What::ForcePush));
    }

    #[cfg(windows)]
    #[test]
    fn tmp_is_the_user_folder_only_in_git_bash() {
        let what = |tool: &str, text: &str, git_bash: bool| {
            classify(tool, &json!({"command": text}), Some("C:\\obra"), false, git_bash).map(|(what, _)| what)
        };
        for text in ["rm -rf /tmp/obra", "bash -c 'rm -rf /tmp/obra'", "eval rm -rf /tmp/obra"] { assert_eq!(what("Bash", text, true), None, "{text}"); }
        for text in ["pwsh -NoProfile -Command Remove-Item /tmp/obra", "pwsh -Command - <<'EOF'\nRemove-Item /tmp/obra\nEOF", "ssh vps rm -r /tmp/obra",
            "ssh vps \"bash -c 'rm -rf /tmp/obra'\"", "ssh vps <<'EOF'\nrm -rf /tmp/obra\nEOF"] {
            assert_eq!(what("Bash", text, true), Some(What::Delete), "{text}");
        }
        for text in ["Remove-Item -Recurse /tmp/obra", "cd /tmp/obra; rm -r saida", "bash -lc 'rm -rf /tmp/obra'"] {
            for tool in ["Bash", "PowerShell"] { assert_eq!(what(tool, text, false), Some(What::Delete), "{tool}: {text}"); }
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
    fn an_unknown_branch_or_folder_does_not_open_the_guard() {
        for (text, what) in [
            ("cd \"$REPO\" && git push", What::Merge), ("git -C \"$DIR\" push origin HEAD", What::Merge), ("cd \"$REPO\" && git push -u origin", What::Merge),
            ("cd \"$REPO\" && git checkout arquivo.rs", What::Delete), ("git -C \"$DIR\" checkout src/.gitignore", What::Delete),
        ] { assert_eq!(seen(text, false), Some(what), "{text}"); }
        for text in ["cd \"$REPO\" && git push -u origin feat/x", "cd \"$REPO\" && git push origin HEAD:feat/x", "cd \"$REPO\" && git checkout feat/x",
            "cd \"$REPO\" && git checkout main", "cd \"$REPO\" && git checkout release/v1.2"] {
            assert_eq!(seen(text, false), None, "{text}");
        }
        assert_eq!(seen("cd \"$REPO\" && git push", true), None);
        let repo = tempfile::tempdir().unwrap();
        let push = |branch: &str| {
            assert!(output(repo.path(), &["init", "-q"]).is_some() && output(repo.path(), &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")]).is_some());
            command("git push", Some(repo.path().to_owned()), false, 0).map(|(what, _)| what)
        };
        assert_eq!((push("feat/x"), push("develop")), (None, Some(What::Merge)));
    }

    #[test]
    fn every_way_of_publishing_to_a_protected_branch_waits() {
        for text in ["git push origin --all", "git push --branches", "git push origin 'refs/heads/*:refs/heads/*'", "git push origin x:heads/main",
            "gh api -X PATCH repos/dono/app/git/refs/heads/main -f sha=abc123", "gh api -X PUT repos/dono/app/contents/README.md -f branch=main -f message=x",
            "gh api -X PUT repos/dono/app/contents/README.md -f message=x", "glab api -X POST projects/1/repository/commits -f branch=develop"] {
            assert_eq!(seen(text, false), Some(What::Merge), "{text}");
        }
        for text in ["git push -o ci.skip origin feat/x", "gh api -X PATCH repos/dono/app/git/refs/heads/feat/x -f sha=abc123",
            "gh api -X PUT repos/dono/app/contents/README.md -f branch=feat/x -f message=x", "gh api repos/dono/app/contents/README.md"] {
            assert_eq!(seen(text, false), None, "{text}");
        }
        let repo = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| assert!(output(repo.path(), args).is_some(), "{args:?}");
        git(&["init", "-q", "-b", "main"]);
        let what = |text: &str| command(text, Some(repo.path().to_owned()), false, 0).map(|(what, _)| what);
        for text in ["git push origin @", "git push -o ci.skip origin"] { assert_eq!(what(text), Some(What::Merge), "{text}"); }
        let target = |text: &str| command(text, Some(repo.path().to_owned()), false, 0).and_then(|(_, (_, target))| target);
        assert_eq!(target("git push origin").as_deref(), Some("main"));
        for text in ["git push origin --all", "git push --branches"] { assert_eq!(target(text), None, "{text}"); }
        git(&["-c", "user.name=a", "-c", "user.email=a@example.com", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "x"]);
        git(&["checkout", "-q", "-b", "feat/x"]);
        assert_eq!(what("git push"), None);
        for config in [["remote.origin.url", "https://exemplo.com/x.git"], ["remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"],
            ["branch.feat/x.remote", "origin"], ["branch.feat/x.merge", "refs/heads/develop"], ["push.default", "upstream"]] { git(&["config", config[0], config[1]]); }
        git(&["update-ref", "refs/remotes/origin/develop", "HEAD"]);
        assert_eq!(what("git push"), Some(What::Merge));
    }

    #[test]
    fn a_script_given_by_here_string_or_find_exec_is_read() {
        for text in ["bash <<< \"rm -rf /srv/x\"", "bash <<<'rm -rf /srv/x'; ls", "find /srv/x -exec sh -c 'rm -rf \"$1\"' _ {} \\;", "find /srv/x -ok rm {} \\;"] {
            assert_eq!(seen(text, false), Some(What::Delete), "{text}");
        }
        for text in ["cat <<< 'rm -rf /srv/x'", "bash <<< 'ls'", "find /srv/x -name '*.rs' -exec grep -n a {} +", "find /tmp/obra -name a -exec rm {} \\;"] {
            assert_eq!(seen(text, false), None, "{text}");
        }
    }

    #[test]
    fn a_path_leaving_the_temporary_folder_is_not_temporary() {
        assert_eq!(seen("rm -rf /tmp/../srv/dados", false), Some(What::Delete));
        assert_eq!(seen("rm -rf /tmp", false), Some(What::Delete));
        assert_eq!(seen("cd /srv && rm -rf dados", false), Some(What::Delete));
        assert_eq!(seen("cd /tmp/obra && rm -rf saida", false), None);
        assert_eq!(seen("cd /tmp/obra && popd && rm -rf saida", false), Some(What::Delete));
        assert_eq!(seen("cd /tmp/obra && chdir /srv && rm -rf dados", false), Some(What::Delete));
    }

    #[test]
    fn a_heredoc_is_text_unless_a_shell_runs_it_and_what_follows_it_is_checked() {
        for (text, what) in [
            ("git commit -F - <<'EOF'\nfix: x\nEOF\ngh pr merge 7 --squash", Some(What::Merge)),
            ("cat > /tmp/corpo.md <<EOF\ntexto\nEOF\ngit push --force", Some(What::ForcePush)),
            ("bash <<EOF\nrm -rf /srv/x\nEOF", Some(What::Delete)), ("ssh vps <<EOF\nreboot\nEOF", Some(What::Restart)),
            ("git commit -F - <<'EOF'\nfix: x\n\ngh pr merge 7\nrm -rf /srv/x\nEOF\ngit push -u origin feat/x", None),
            ("git commit -m \"$(cat <<'EOF'\nfix: \"x\"; y\n\nrm -rf /srv/x\nEOF\n)\"", None),
            ("cat <<\\EOF > /tmp/a\nrm -rf /srv/x\nEOF\ngh pr merge 7", Some(What::Merge)), ("cat <<\\EOF > /tmp/a\nrm -rf /srv/x\nEOF\nls", None),
            ("echo $((1<<4))\ngh pr merge 7", Some(What::Merge)), ("echo $((1 << n))\ngh pr merge 7", Some(What::Merge)),
            ("grep '<<EOF' x\ngh pr merge 7", Some(What::Merge)), ("grep \"<<EOF\" x\ngh pr merge 7", Some(What::Merge)),
            ("ssh vps 'cat > nota.txt' <<EOF\nreboot\nEOF", None),
        ] { assert_eq!(seen(text, false), what, "{text}"); }
    }

    #[test]
    fn a_comment_and_a_redirect_are_not_arguments_and_hide_nothing() {
        for text in ["rm -rf /tmp/rascunho # limpa o temporário", "git push -u origin feat/x # depois abre PR para main", "# gh pr merge 7\nls",
            "git commit -m \"usa \\\"rm\\\"; gh pr merge 7\"", "rm -f /tmp/a &> /tmp/b", "rm -f /tmp/a >/tmp/b 2>&1 # it's"] {
            assert_eq!(seen(text, false), None, "{text}");
        }
        for (text, what) in [
            ("# it's\ngh pr merge 7", What::Merge), ("ls # it's\nrm -rf /srv/x", What::Delete), ("rm -rf '/srv/#x' /tmp/a", What::Delete),
            ("bash -c '>log; rm -rf /srv/x'", What::Delete), ("rm -rf '>x'", What::Delete), ("rm -rf /srv/x 2>/dev/null", What::Delete),
        ] { assert_eq!(seen(text, false), Some(what), "{text}"); }
    }

    #[test]
    fn the_program_is_found_behind_shell_words_wrappers_and_their_values() {
        for (text, what) in [
            ("for b in a b; do git branch -D $b; done", What::Delete), ("for d in a b; do rm -rf ~/projeto/$d; done", What::Delete),
            ("if gh pr checks 7; then gh pr merge 7; fi", What::Merge), ("if ! true; then { sudo reboot; }; fi", What::Restart),
            ("sudo -u postgres rm -rf /srv/x", What::Delete), ("timeout -s KILL 5 sudo -u x reboot", What::Restart),
            ("git branch --merged | xargs -I {} git branch -D {}", What::Delete), ("ls | xargs -I {} rm -rf {}", What::Delete),
            ("ls | xargs -I {} sh -c 'rm -rf {}'", What::Delete), ("find ~/projeto -name '*.db' | xargs rm", What::Delete),
            ("git ls-files -o | xargs -0 rm", What::Delete), ("rm $(git ls-files -o)", What::Delete),
            ("find -name '*.sqlite' -delete", What::Delete), ("find -L /srv -delete", What::Delete),
            ("ssh vps rm -rf /srv/dados", What::Delete), ("ssh vps sudo reboot", What::Restart), ("ssh vps 'reboot'", What::Restart),
            ("ssh -p 22 vps systemctl restart hangar", What::Restart),
        ] { assert_eq!(seen(text, false), Some(what), "{text}"); }
        for text in ["for f in a b; do cargo check -p $f; done", "ls | xargs -I {} echo {}", "ssh vps uptime", "ssh vps systemctl status hangar",
            "find -name '*.rs'", "find /tmp/obra \\( -name a -o -name b \\) -delete", "command -v xdg-open",
            "rm -f /tmp/a 2>/dev/null", "rm -rf /tmp/a > /dev/null 2>&1", "rm -f /tmp/a \\\n  /tmp/b"] {
            assert_eq!(seen(text, false), None, "{text}");
        }
    }

    #[test]
    fn the_folder_follows_only_a_sure_cd_of_the_same_shell() {
        for text in ["(cd /tmp/obra && make); rm -rf dados", "((cd /tmp/obra && make); rm -rf dados)", "cd /tmp/obra && cd - && rm -rf dados",
            "cd /tmp/obra && cd -P /srv && rm -rf dados", "cd /tmp/obra && Set-Location -Path /srv && rm -rf dados"] {
            let found = command(text, Some(PathBuf::from("/srv/projeto")), false, 0).map(|(what, _)| what);
            assert_eq!(found, Some(What::Delete), "{text}");
        }
        for text in ["(cd /tmp/obra && rm -rf saida)", "cd -P /tmp/obra && rm -rf saida", "cd /tmp/obra && (cd /srv && make); rm -rf saida"] {
            assert_eq!(seen(text, false), None, "{text}");
        }
    }

    #[test]
    fn the_forge_api_and_a_repo_option_do_not_hide_the_action() {
        for (text, what) in [
            ("gh -R dono/app pr merge 7", What::Merge), ("glab -R dono/app mr merge 7", What::Merge), ("glab mr delete 7", What::Delete),
            ("gh api repos/dono/app/merges -f base=main -f head=feat/x", What::Merge),
            ("gh api graphql -f query='mutation { mergePullRequest(input: {}) { clientMutationId } }'", What::Merge),
            ("glab api -X PUT projects/1/merge_requests/7/merge", What::Merge),
            ("glab api -X DELETE projects/1/repository/branches/velha", What::Delete),
        ] { assert_eq!(seen(text, false), Some(what), "{text}"); }
        for text in ["gh -R dono/app pr view 7", "gh api repos/a/b/pulls/7", "gh api repos/a/b/pulls/7/merge", "glab api projects/1/merge_requests/7",
            "gh api repos/a/b/issues/7/comments -f body='veja /merge'", "gh api -X GET search/issues -f q=x"] {
            assert_eq!(seen(text, false), None, "{text}");
        }
        assert_eq!(seen("glab api -X PUT projects/1/merge_requests/7/merge", true), None);
    }

    #[test]
    fn throwing_away_uncommitted_work_waits_and_changing_branch_does_not() {
        for text in ["git checkout -- .", "git checkout .", "git checkout --theirs .", "git checkout HEAD -- src/lib.rs", "git checkout -f main", "git restore .",
            "git restore --staged --worktree src/lib.rs", "git switch -f main", "git switch --discard-changes main"] {
            assert_eq!(seen(text, true), Some(What::Delete), "{text}");
        }
        for text in ["git checkout feat/x", "git checkout main --", "git checkout -b feat/y origin/main", "git switch main", "git switch -c feat/z",
            "git restore --staged src/lib.rs", "git restore -S .", "git clean -nfd", "git clean -f --dry-run"] {
            assert_eq!(seen(text, false), None, "{text}");
        }
    }

    #[test]
    fn checking_out_a_file_waits_and_a_branch_named_like_a_folder_does_not() {
        let repo = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| assert!(output(repo.path(), args).is_some(), "{args:?}");
        git(&["init", "-q", "-b", "main"]);
        git(&["-c", "user.name=a", "-c", "user.email=a@example.com", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "x"]);
        git(&["branch", "docs"]);
        for dir in ["src", "docs"] { std::fs::create_dir(repo.path().join(dir)).unwrap(); }
        std::fs::write(repo.path().join("src/lib.rs"), "x").unwrap();
        let what = |text: &str| command(text, Some(repo.path().to_owned()), true, 0).map(|(what, _)| what);
        for text in ["git checkout src/lib.rs", "git checkout src", "git checkout HEAD~1 src/lib.rs", "cd src && git checkout lib.rs"] {
            assert_eq!(what(text), Some(What::Delete), "{text}");
        }
        for text in ["git checkout docs", "git checkout main", "git checkout feat/nova", "git checkout -b src origin/main"] { assert_eq!(what(text), None, "{text}"); }
    }

    #[test]
    fn killing_the_server_by_its_port_waits() {
        for text in ["kill -9 $(lsof -ti:8765)", "lsof -ti:8765 | xargs kill -9", "PID=$(pgrep -f hangar-server); kill -s KILL $PID"] {
            assert_eq!(seen(text, false), Some(What::Restart), "{text}");
        }
        for text in ["kill $PID", "kill -9 $(lsof -ti:3000)", "curl http://127.0.0.1:8765/api/health & kill $!",
            "cd /home/x/.hangar/worktrees/hangar/feat && kill $PID", "cargo check -p hangar-server; kill $PID"] {
            assert_eq!(seen(text, false), None, "{text}");
        }
    }

    #[test]
    fn hangar_send_waits_only_where_the_tool_does() {
        for (text, what) in [
            ("hangar-send --webhooks create --name x --port 3000", What::Message), ("hangar-send --webhooks --json resume a1", What::Message),
            ("hangar-send --pedir-par @ana", What::Message), ("scripts/hangar-send --continuar-em vps", What::Restart),
            ("hangar-send --api POST /api/sessions/s1/move '{\"machine\":\"vps\"}'", What::Restart),
        ] { assert_eq!(seen(text, false), Some(what), "{text}"); }
        for text in ["hangar-send outra 'depois rode gh pr merge 7'", "hangar-send --group pronto", "hangar-send --new filha /tmp", "hangar-send --list",
            "hangar-send --webhooks", "hangar-send --webhooks --json list", "hangar-send --webhooks pause a1",
            "hangar-send --api POST /api/sessions/s1/move '{\"cwd\":\"/srv/x\"}'"] {
            assert_eq!(seen(text, false), None, "{text}");
        }
    }

    #[test]
    fn opening_the_session_browser_waits_and_using_it_does_not() {
        assert_eq!(seen("hangar-preview open http://localhost:3000", false), Some(What::Window));
        assert_eq!(seen("hangar-preview --sessao x open /tmp/a.html", false), Some(What::Window));
        for text in ["hangar-preview shot", "hangar-preview click @e1", "hangar-preview text open"] { assert_eq!(seen(text, false), None, "{text}"); }
    }

    #[test]
    fn a_connector_reads_but_does_not_write_and_the_screen_is_only_looked_at() {
        let what = |tool: &str| classify(tool, &json!({}), None, true, false).map(|(what, _)| what);
        assert_eq!(what("mcp__claude_ai_Slack__slack_send_message"), Some(What::Message));
        assert_eq!(what("mcp__claude_ai_Slack__slack_read_channel"), None);
        assert_eq!(what("mcp__claude_ai_Notion__notion-create-view"), Some(What::Message));
        assert_eq!(what("mcp__claude_ai_Notion__notion-update-view"), Some(What::Message));
        assert_eq!(what("mcp__claude_ai_Atlassian__getJiraIssue"), None);
        assert_eq!(what("mcp__claude_ai_Atlassian__searchJiraIssuesUsingJql"), None);
        assert_eq!(what("mcp__claude_ai_Atlassian__addCommentToJiraIssue"), Some(What::Message));
        for read in ["Atlassian__atlassianUserInfo", "Google_Drive__download_file_content", "Google_Calendar__suggest_time"] {
            assert_eq!(what(&format!("mcp__claude_ai_{read}")), None, "{read}");
        }
        assert_eq!(what("mcp__hangar-computer-control__objetivo"), Some(What::Window));
        assert_eq!(what("mcp__hangar-computer-control__ver_tela"), None);
        assert_eq!(what("mcp__outro__send"), None);
    }
}
