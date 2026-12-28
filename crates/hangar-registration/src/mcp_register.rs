//! `hangar-server mcp-register`: o MCP `hangar` em cada conta do Claude (`mcpServers.hangar`, com
//! `headersHelper`: o token nunca entra no ambiente da sessão), no `config.toml` de cada conta do
//! Codex (bloco marcado com `http_headers`), no `mcp_config.json` de cada conta do Antigravity e no
//! `mcp.servers` do `opencode.json(c)` global (pelo `mcp-stdio`), mais a liberação das ferramentas de
//! recado no `~/.claude/settings.json` principal e no `settings.json` do `agy`. Idempotente; uma conta
//! com problema não impede as outras.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use hangar_core::config_lock::{ConfigLock, LockError, lock_config_within, lock_path};
use hangar_opencode::config::{ConfigSupport, config_support, version_text};
use hangar_core::orq_codec::codec;
use serde_json::{Value, json};

use crate::{Invocation, files};

const START: &str = "# >>> hangar: mcp";
const END: &str = "# <<< hangar: mcp";
/// A tool do cofre espera o dono por até 10 min, e o `new_session` noutra máquina espera o clone lá e a abertura
/// (`placement` no servidor confere); sem isso o Claude e o Codex cortam a chamada em 60 s.
pub const TOOL_TIMEOUT_S: u64 = 900;
/// Só as ferramentas de recado: `Bash(hangar-send:*)` ou `mcp__hangar__*` liberariam também criar
/// sessão em bypass, e uma sessão que pede aprovação escaparia por ela.
const PERMISSIONS: [&str; 4] = ["mcp__hangar__send", "mcp__hangar__group", "mcp__hangar__sessions", "mcp__hangar__who_am_i"];
/// Passa do prazo em que a trava largada por um processo morto vence (10 s): o instalador espera o
/// servidor ou o Claude Code largar o arquivo em vez de virar pendência.
const LOCK_WAIT: Duration = Duration::from_secs(12);

/// A trava do Claude Code no arquivo de verdade, a mesma que o servidor pega: sem ela, quem leu antes
/// regrava a cópia dele por cima da nossa.
fn lock(target: &Path, wait: Duration) -> Result<ConfigLock, String> {
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).map_err(|error| files::os_error(&error, dir))?;
    }
    lock_config_within(target, wait).map_err(|error| match error {
        LockError::Io(error) => files::os_error(&error, &lock_path(target)),
        busy => busy.to_string(),
    })
}

pub fn cli(args: &[String]) -> ExitCode {
    crate::cli(args, "mcp-register", false, run)
}

pub fn run(invocation: &Invocation, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    run_with_lock_wait(invocation, out, err, LOCK_WAIT)
}

/// `run` com a espera da trava dada por quem chama: o teste prova a trava ocupada sem esperar a do instalador.
pub fn run_with_lock_wait(invocation: &Invocation, out: &mut dyn Write, err: &mut dyn Write, lock_wait: Duration) -> u8 {
    let env_path = files::env_file(invocation);
    let env = match files::read_env(&env_path) {
        Ok(env) => env,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let _ = writeln!(err, "erro: .env não encontrado: {}", env_path.display());
            return 1;
        }
        Err(error) => {
            let _ = writeln!(err, "erro: não consegui ler {}: {}", env_path.display(), files::os_error(&error, &env_path));
            return 1;
        }
    };
    let Some(token) = env.get("cp_auth_token").filter(|token| !token.is_empty()) else {
        let _ = writeln!(err, "erro: CP_AUTH_TOKEN ausente no backend/.env");
        return 1;
    };
    let port = env.get("cp_port").filter(|port| !port.is_empty()).map_or("8765", String::as_str);
    let url = format!("http://127.0.0.1:{port}/mcp/");
    let home = invocation.target_home();
    // O Windows não executa o atalho sem extensão; o `.cmd` vem do instalador.
    let helper = home.join(".local").join("bin").join(if invocation.windows { "hangar-mcp-headers.cmd" } else { "hangar-mcp-headers" });
    let entry = json!({"type": "http", "url": url, "headersHelper": helper.to_string_lossy(), "timeout": TOOL_TIMEOUT_S * 1000});
    // Com `--home` a casa não é a do processo: o `CLAUDE_CONFIG_DIR` dele apontaria para fora dela.
    let config_dir = invocation.home_arg.is_none().then(|| invocation.vars.get("CLAUDE_CONFIG_DIR")).flatten();
    let claude_ok = claude(&home, config_dir.map(String::as_str), &entry, lock_wait, out, err);
    let settings_ok = claude_permissions(&home.join(".claude").join("settings.json"), lock_wait, out, err);
    let codex_ok = codex(&home, &codex_block(&url, token), out, err);
    let launcher = home.join(".local").join("bin").join(if invocation.windows { "hangar-mcp-stdio.cmd" } else { "hangar-mcp-stdio" });
    let agy_ok = agy(&home, &launcher, out, err);
    if !claude_ok {
        let _ = writeln!(err, "erro: alguma conta do Claude ficou sem o MCP hangar (veja acima)");
    }
    if !codex_ok {
        let _ = writeln!(err, "erro: alguma conta do Codex ficou sem o MCP hangar (veja acima)");
    }
    if !agy_ok {
        let _ = writeln!(err, "erro: alguma conta do Antigravity ficou sem o MCP hangar (veja acima)");
    }
    let opencode_file = opencode_config_path(invocation, &home);
    let opencode_ok = opencode(&opencode_file, &launcher, &invocation.vars, &home, lock_wait, out, err);
    if !opencode_ok {
        let _ = writeln!(err, "erro: o MCP hangar no OpenCode ficou sem registro (veja acima)");
    }
    // O OpenCode é acessório: falha dele vira pendência na linha `erro:`, sem travar atualização nem instalação.
    u8::from(!(claude_ok && settings_ok && codex_ok && agy_ok))
}

/// O arquivo de configuração global do OpenCode: `OPENCODE_CONFIG` quando aponta um arquivo, senão
/// `OPENCODE_CONFIG_DIR`, `$XDG_CONFIG_HOME/opencode` ou `~/.config/opencode`, com `opencode.json` ou
/// `opencode.jsonc` se já existir. `--home` ignora as variáveis do processo.
fn opencode_config_path(invocation: &Invocation, home: &Path) -> PathBuf {
    let from_env = |name: &str| {
        invocation.home_arg.is_none()
            .then(|| invocation.vars.get(name).map(String::as_str))
            .flatten()
            .filter(|value| !value.is_empty() && Path::new(value).is_absolute())
    };
    if let Some(file) = from_env("OPENCODE_CONFIG") {
        return PathBuf::from(file);
    }
    let dir = if let Some(dir) = from_env("OPENCODE_CONFIG_DIR") {
        PathBuf::from(dir)
    } else if let Some(base) = from_env("XDG_CONFIG_HOME") {
        Path::new(base).join("opencode")
    } else {
        home.join(".config").join("opencode")
    };
    let json = dir.join("opencode.json");
    if json.exists() {
        return json;
    }
    let jsonc = dir.join("opencode.jsonc");
    if jsonc.exists() {
        return jsonc;
    }
    json
}

fn opencode(file: &Path, launcher: &Path, env: &std::collections::BTreeMap<String, String>, home: &Path, lock_wait: Duration, out: &mut dyn Write, err: &mut dyn Write) -> bool {
    match config_support(env, Some(home)) {
        ConfigSupport::Supported => {}
        ConfigSupport::TooOld(version) => {
            let _ = writeln!(err, "erro: {}: OpenCode {} é antigo e não aceita mcp.servers — atualize o OpenCode; pulado", file.display(), version_text(version));
            return false;
        }
        ConfigSupport::Unknown => {
            let _ = writeln!(err, "erro: {}: não deu para ler a versão do OpenCode — mcp.servers não gravado; pulado", file.display());
            return false;
        }
    }
    match opencode_account(file, launcher, lock_wait, out, err) {
        Ok(()) => true,
        Err(detail) => {
            let _ = writeln!(err, "erro: {}: MCP hangar não registrado: {detail}", file.display());
            false
        }
    }
}

fn opencode_account(file: &Path, launcher: &Path, lock_wait: Duration, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), String> {
    let target = files::through_links(file);
    let _lock = lock(&target, lock_wait)?;
    let exists = target.exists();
    let (mut data, comments) = if exists {
        let bytes = std::fs::read(&target).map_err(|error| files::os_error(&error, file))?;
        let text = std::str::from_utf8(&bytes).map_err(|_| "o arquivo não é texto UTF-8".to_owned())?;
        let text = text.trim_start_matches('\u{feff}');
        if text.trim().is_empty() {
            (json!({}), false)
        } else {
            let Some(parsed) = hangar_core::jsonc::parse(text) else {
                let _ = writeln!(err, "erro: {} não é JSONC válido — pulado", file.display());
                return Ok(());
            };
            (parsed, hangar_core::jsonc::has_comments(text))
        }
    } else {
        (json!({}), false)
    };
    let Value::Object(map) = &mut data else { return Err("o arquivo não é um objeto JSON".into()) };
    let current = map.get("mcp").and_then(Value::as_object)
        .and_then(|mcp| mcp.get("servers")).and_then(Value::as_object)
        .and_then(|servers| servers.get("hangar"));
    let wanted = opencode_entry(current, launcher);
    if current == Some(&wanted) {
        return Ok(());
    }
    if comments {
        let snippet = serde_json::to_string_pretty(&json!({"hangar": wanted}))
            .unwrap_or_else(|_| format!("{{\"hangar\": {wanted}}}"));
        let _ = writeln!(err, "erro: {}: comentários JSONC — não regravo para não apagá-los; acrescente em mcp.servers:\n{snippet}", file.display());
        return Ok(());
    }
    let mcp = map.entry("mcp").or_insert_with(|| json!({}));
    let Value::Object(mcp) = mcp else { return Err("mcp não é um objeto".into()) };
    let servers = mcp.entry("servers").or_insert_with(|| json!({}));
    let Value::Object(servers) = servers else { return Err("mcp.servers não é um objeto".into()) };
    servers.insert("hangar".into(), wanted);
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).map_err(|error| files::os_error(&error, dir))?;
    }
    let text = serde_json::to_string_pretty(&data).map_err(|error| error.to_string())?;
    let mode = if exists { files::mode_of(&target).unwrap_or(0o644) } else { 0o644 };
    files::replace(&target, format!("{text}\n").as_bytes(), mode)?;
    let _ = writeln!(out, "ok: MCP hangar em {}", file.display());
    Ok(())
}

fn opencode_entry(current: Option<&Value>, launcher: &Path) -> Value {
    let mut entry = match current {
        Some(Value::Object(map)) => map.clone(),
        _ => serde_json::Map::new(),
    };
    for key in ["url", "headers", "oauth"] {
        entry.remove(key);
    }
    entry.insert("type".into(), json!("local"));
    entry.insert("command".into(), json!([launcher.to_string_lossy()]));
    Value::Object(entry)
}

/// Cada conta do `agy` já usada (a pasta de dados existe). O `agy` só manda cabeçalho fixo ao MCP HTTP: a
/// identidade da sessão vem do `mcp-stdio`, que herda o ambiente dela, e o token ele lê do `.env`.
fn agy(home: &Path, launcher: &Path, out: &mut dyn Write, err: &mut dyn Write) -> bool {
    let mut all_ok = true;
    for account in hangar_antigravity::paths::known_accounts(home) {
        if !account.data_dir(home).is_dir() {
            continue;
        }
        let file = account.mcp_config_path(home);
        if let Err(detail) = agy_account(&file, launcher, out, err) {
            let _ = writeln!(err, "erro: {}: MCP hangar não registrado: {detail}", file.display());
            all_ok = false;
        }
        let settings = account.settings_path(home);
        match hangar_antigravity::settings::allow(&settings, &hangar_antigravity::settings::HANGAR_RULES) {
            Ok(true) => { let _ = writeln!(out, "ok: recado pelo MCP hangar liberado em {}", settings.display()); }
            Ok(false) => {}
            // Como no Claude: arquivo da pessoa ilegível é pulado com aviso, não regravado.
            Err(hangar_antigravity::hooks::Error::Unreadable(why)) => {
                let _ = writeln!(err, "erro: {} ilegível ({why}) — liberação do recado não gravada", settings.display());
            }
            Err(error) => {
                let _ = writeln!(err, "erro: {}: liberação do recado não gravada: {error}", settings.display());
                all_ok = false;
            }
        }
    }
    all_ok
}

/// A entrada `hangar` que o Hangar quer: o lançador estável, sem argumento, com o prazo do cofre. O que a
/// pessoa pôs nela (`disabled`, `enabledTools`…) fica; transporte HTTP antigo sai.
fn agy_entry(current: Option<&Value>, launcher: &Path) -> Value {
    let mut entry = match current {
        Some(Value::Object(map)) => map.clone(),
        _ => serde_json::Map::new(),
    };
    for key in ["serverUrl", "url", "httpUrl", "headers"] {
        entry.remove(key);
    }
    entry.insert("command".into(), json!(launcher.to_string_lossy()));
    entry.insert("args".into(), json!([]));
    entry.insert("timeoutSeconds".into(), json!(TOOL_TIMEOUT_S));
    Value::Object(entry)
}

fn agy_account(file: &Path, launcher: &Path, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), String> {
    let target = files::through_links(file);
    let exists = target.exists();
    let mut data = if exists {
        let text = std::fs::read_to_string(&target).map_err(|error| files::os_error(&error, file))?;
        let text = text.trim_start_matches('\u{feff}');
        // O `agy` cria o arquivo vazio.
        if text.trim().is_empty() {
            json!({})
        } else if let Ok(parsed) = serde_json::from_str::<Value>(text) {
            parsed
        } else {
            let _ = writeln!(err, "erro: {} não é JSON válido — pulado", file.display());
            return Ok(());
        }
    } else {
        json!({})
    };
    let Value::Object(map) = &mut data else { return Err("o arquivo não é um objeto JSON".into()) };
    let Value::Object(servers) = map.entry("mcpServers").or_insert_with(|| json!({})) else {
        return Err("mcpServers não é um objeto".into());
    };
    let wanted = agy_entry(servers.get("hangar"), launcher);
    if servers.get("hangar") == Some(&wanted) {
        return Ok(());
    }
    servers.insert("hangar".into(), wanted);
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).map_err(|error| files::os_error(&error, dir))?;
    }
    let text = serde_json::to_string_pretty(&data).map_err(|error| error.to_string())?;
    let mode = if exists { files::mode_of(&target).unwrap_or(0o644) } else { 0o644 };
    files::replace(&target, format!("{text}\n").as_bytes(), mode)?;
    let _ = writeln!(out, "ok: MCP hangar em {}", file.display());
    Ok(())
}

/// `~/.claude.json`, o que a conta padrão lê com `CLAUDE_CONFIG_DIR` (criado se a pasta existe) e cada
/// `~/.claude-*/.claude.json` que já existe; pasta `.lock` não é conta.
fn claude_accounts(home: &Path, config_dir: Option<&str>) -> Vec<PathBuf> {
    let mut accounts: Vec<PathBuf> = std::fs::read_dir(home).into_iter().flatten().flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with(".claude-") && !name.ends_with(".lock")
        })
        .map(|entry| entry.path().join(".claude.json"))
        .filter(|file| file.is_file())
        .collect();
    accounts.sort();
    let main = home.join(".claude.json");
    let default = hangar_core::account_env::default_claude_json(home, config_dir);
    let same = |file: &Path| file == default || hangar_core::fs::same_file(file, &default);
    // Como o principal, o da conta padrão nasce com a entrada se falta: o CLI o cria depois sem ela.
    let listed = !default.parent().is_some_and(Path::is_dir) || same(&main) || accounts.iter().any(|account| same(account));
    std::iter::once(main).chain((!listed).then_some(default)).chain(accounts).collect()
}

fn claude(home: &Path, config_dir: Option<&str>, entry: &Value, lock_wait: Duration, out: &mut dyn Write, err: &mut dyn Write) -> bool {
    let mut all_ok = true;
    for file in claude_accounts(home, config_dir) {
        if let Err(detail) = claude_account(&file, entry, lock_wait, out, err) {
            let _ = writeln!(err, "erro: {}: MCP hangar não registrado: {detail}", file.display());
            all_ok = false;
        }
    }
    all_ok
}

fn claude_account(file: &Path, entry: &Value, lock_wait: Duration, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), String> {
    // Link segue link: grava-se no arquivo de verdade, com o modo dele.
    let target = files::through_links(file);
    let _lock = lock(&target, lock_wait)?;
    let exists = target.exists();
    let mut data = if exists {
        let bytes = std::fs::read(&target).map_err(|error| files::os_error(&error, file))?;
        let parsed = std::str::from_utf8(&bytes).ok().and_then(codec::loads);
        let Some(parsed) = parsed else {
            // Pular segue saindo 0, como antes; o `erro:` faz o instalador contar a conta como pendência.
            let _ = writeln!(err, "erro: {} não é JSON válido — pulado", file.display());
            return Ok(());
        };
        parsed
    } else {
        json!({})
    };
    // As frases do `AttributeError` de antes: o JSON é válido, mas não tem o formato de uma conta.
    let kind = files::py_type(&data);
    let Value::Object(map) = &mut data else {
        return Err(format!("'{kind}' object has no attribute 'setdefault'"));
    };
    let servers = map.entry("mcpServers").or_insert_with(|| json!({}));
    let kind = files::py_type(servers);
    let Value::Object(servers) = servers else {
        return Err(format!("'{kind}' object has no attribute 'get'"));
    };
    if servers.get("hangar") == Some(entry) {
        return Ok(());
    }
    servers.insert("hangar".into(), entry.clone());
    // O .claude.json guarda dados da conta: o modo do original fica, e o temporário nasce fechado.
    let mode = if exists { files::mode_of(&target).unwrap_or(0o600) } else { 0o600 };
    files::replace(&target, codec::dumps_indented_ascii(&data, 2).as_bytes(), mode)?;
    let _ = writeln!(out, "ok: MCP hangar em {}", file.display());
    Ok(())
}

/// Acrescenta as liberações que faltam em `permissions.allow`. `Some(true)` = mudou; `None` = formato
/// inesperado.
pub fn with_permissions(data: &mut Value) -> Option<bool> {
    let Value::Object(map) = data else { return None };
    let Value::Object(permissions) = map.entry("permissions").or_insert_with(|| json!({})) else { return None };
    let Value::Array(allow) = permissions.entry("allow").or_insert_with(|| json!([])) else { return None };
    let missing: Vec<Value> = PERMISSIONS.iter().map(|p| json!(p)).filter(|p| !allow.contains(p)).collect();
    let changed = !missing.is_empty();
    allow.extend(missing);
    Some(changed)
}

/// Só o settings.json principal: o espelho do `hangar-conta` leva às contas, e a cópia delas é refeita.
fn claude_permissions(file: &Path, lock_wait: Duration, out: &mut dyn Write, err: &mut dyn Write) -> bool {
    let _lock = match lock(&files::through_links(file), lock_wait) {
        Ok(held) => held,
        Err(detail) => {
            let _ = writeln!(err, "erro: {}: liberação do recado não gravada: {detail}", file.display());
            return false;
        }
    };
    let mut data = if file.exists() {
        let parsed = std::fs::read(file).ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|text| codec::loads(&text));
        let Some(parsed) = parsed else {
            let _ = writeln!(err, "erro: {} ilegível — liberação do recado não gravada", file.display());
            return true;
        };
        parsed
    } else {
        json!({})
    };
    match with_permissions(&mut data) {
        None => {
            let _ = writeln!(err, "erro: {} tem permissions num formato inesperado — liberação não gravada", file.display());
            return true;
        }
        Some(false) => return true,
        Some(true) => {}
    }
    let written = (|| {
        let text = codec::dumps_indented_utf8(&data, 2).map_err(|detail| detail.to_owned())?;
        // Como o `.claude.json`: grava no alvo do link (o link fica) e mantém o modo do arquivo.
        let target = files::through_links(file);
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).map_err(|error| files::os_error(&error, dir))?;
        }
        let mode = files::mode_of(&target).unwrap_or(0o644);
        files::replace(&target, format!("{text}\n").as_bytes(), mode)
    })();
    match written {
        Ok(()) => {
            let _ = writeln!(out, "ok: recado pelo MCP hangar liberado em {}", file.display());
            true
        }
        Err(detail) => {
            let _ = writeln!(err, "erro: {}: liberação do recado não gravada: {detail}", file.display());
            false
        }
    }
}

/// O bloco marcado do Codex. Token e porta vão escapados: um `"` no token não quebra o TOML.
pub fn codex_block(url: &str, token: &str) -> String {
    [
        START,
        "[mcp_servers.hangar]",
        &format!("url = {}", files::toml_string(url)),
        &format!("tool_timeout_sec = {TOOL_TIMEOUT_S}"),
        &format!("http_headers = {{ \"Authorization\" = {} }}", files::toml_string(&format!("Bearer {token}"))),
        "env_http_headers = { \"X-Hangar-Key\" = \"CP_SESSION_KEY\", \"X-Hangar-Pane\" = \"TMUX_PANE\", \
         \"X-Hangar-Session\" = \"CP_SESSION_NAME\", \"X-Hangar-Jev\" = \"HANGAR_JEV\" }",
        END,
        "",
    ]
    .join("\n")
}

/// `~/.codex` e cada `~/.codex-*`. Pasta `.lock` e conta adicional vazia não são conta do Codex.
fn codex_homes(home: &Path) -> Vec<PathBuf> {
    let mut extra: Vec<PathBuf> = std::fs::read_dir(home).into_iter().flatten().flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with(".codex-") && !name.ends_with(".lock")
        })
        .map(|entry| entry.path())
        .filter(|dir| dir.is_dir() && std::fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_some()))
        .collect();
    extra.sort();
    let main = home.join(".codex");
    std::iter::once(main).filter(|dir| dir.is_dir()).chain(extra).collect()
}

fn codex(home: &Path, block: &str, out: &mut dyn Write, err: &mut dyn Write) -> bool {
    let mut all_ok = true;
    for dir in codex_homes(home) {
        let file = dir.join("config.toml");
        if let Err(detail) = codex_account(&file, block, out) {
            let _ = writeln!(err, "erro: {}: MCP hangar não registrado: {detail}", file.display());
            all_ok = false;
        }
    }
    all_ok
}

fn codex_account(file: &Path, block: &str, out: &mut dyn Write) -> Result<(), String> {
    let target = files::through_links(file);
    let raw = if target.exists() {
        std::fs::read(&target).map_err(|error| files::os_error(&error, file))?
    } else {
        Vec::new()
    };
    let raw = String::from_utf8(raw).map_err(|_| "o arquivo não é texto UTF-8".to_owned())?;
    // O app do Codex grava CRLF no Windows: a linha nova sai no mesmo fim de linha do arquivo.
    let crlf = raw.contains("\r\n");
    let text = files::universal_newlines(&raw);
    let updated = codex_config(&text, block);
    if updated == text {
        return Ok(());
    }
    if !keeps_the_rest(&text, &updated) {
        return Err("a troca mudaria outras configurações do arquivo; nada foi gravado".into());
    }
    let updated = if crlf { updated.replace('\n', "\r\n") } else { updated };
    // O config.toml guarda credencial: 0600 sempre.
    files::replace(&target, updated.as_bytes(), 0o600)?;
    let _ = writeln!(out, "ok: MCP hangar em {}", file.display());
    Ok(())
}

/// Config com um único `[mcp_servers.hangar]` em dia: trocado no lugar quando o arquivo já o tem, senão o
/// bloco marcado no fim.
pub fn codex_config(text: &str, block: &str) -> String {
    if codex_has_hangar(text, block) {
        return text.to_owned();
    }
    if let Some(updated) = updated_in_place(text, block) {
        return updated;
    }
    let base = without_hangar(text);
    let base = base.trim_end_matches('\n');
    if base.is_empty() { block.to_owned() } else { format!("{base}\n\n{block}") }
}

/// Só as chaves do bloco mudam; o resto do arquivo, a ordem e o que a pessoa pôs no próprio servidor
/// (`enabled`, aprovações em `tools`) ficam. `None` sem o servidor ou com o arquivo fora do TOML.
fn updated_in_place(text: &str, block: &str) -> Option<String> {
    let mut doc: toml_edit::DocumentMut = text.parse().ok()?;
    let wanted: toml_edit::DocumentMut = block.parse().ok()?;
    let server = doc.get_mut("mcp_servers")?.as_table_like_mut()?.get_mut("hangar")?.as_table_like_mut()?;
    // Com chave de servidor por comando ou de outro login ao lado da URL, o Codex recusa a entrada.
    for key in ["command", "args", "env", "env_vars", "cwd", "bearer_token", "bearer_token_env_var"] {
        server.remove(key);
    }
    for (key, item) in wanted.get("mcp_servers")?.get("hangar")?.as_table_like()?.iter() {
        server.insert(key, item.clone());
    }
    Some(doc.to_string())
}

/// Para o arquivo que o Codex já não lê (o servidor duplicado, por exemplo): tira as linhas dos marcadores e
/// as seções `[mcp_servers.hangar]` e `[mcp_servers.hangar.*]`, cada uma até a próxima. O que está entre os
/// marcadores não é todo do Hangar: o Codex grava as tabelas novas antes do comentário do fim.
fn without_hangar(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut removing = false;
    for line in text.split_inclusive('\n') {
        let head = line.trim_start();
        if head.starts_with(START) || head.starts_with(END) {
            removing = false;
            continue;
        }
        if hangar_header(&head.replace([' ', '"', '\''], "")) {
            removing = true;
            continue;
        }
        if head.starts_with('[') {
            removing = false;
        }
        // O comentário depois da seção costuma ser o da seguinte.
        if removing && !head.starts_with('#') {
            continue;
        }
        out.push_str(line);
    }
    out
}

/// Fora do `[mcp_servers.hangar]`, os dois textos dizem o mesmo. Arquivo que já não era TOML não tem o que comparar.
fn keeps_the_rest(before: &str, after: &str) -> bool {
    let rest = |text: &str| {
        let mut doc: toml::Table = toml::from_str(text).ok()?;
        if let Some(toml::Value::Table(servers)) = doc.get_mut("mcp_servers") {
            servers.remove("hangar");
            if servers.is_empty() {
                doc.remove("mcp_servers");
            }
        }
        Some(doc)
    };
    rest(before).is_none_or(|before| rest(after).is_some_and(|after| after == before))
}

fn hangar_header(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("[mcp_servers.hangar") else { return false };
    rest.starts_with(']') || rest.strip_prefix('.').is_some_and(|tail| tail.contains(']'))
}

/// A tabela `[mcp_servers.hangar]` de um `config.toml` do Codex, em qualquer formato TOML.
pub fn codex_hangar_server(text: &str) -> Option<toml::Table> {
    let mut doc: toml::Table = toml::from_str(text).ok()?;
    let toml::Value::Table(mut servers) = doc.remove("mcp_servers")? else { return None };
    match servers.remove("hangar")? {
        toml::Value::Table(server) => Some(server),
        _ => None,
    }
}

/// O config já registra o MCP `hangar` com tudo o que o bloco declara, em qualquer formato TOML.
/// Conferir só URL e token deixaria passar um servidor sem os cabeçalhos de identidade.
fn codex_has_hangar(text: &str, block: &str) -> bool {
    let (Some(server), Some(expected)) = (codex_hangar_server(text), codex_hangar_server(block)) else { return false };
    expected.iter().all(|(key, value)| server.get(key) == Some(value))
}
