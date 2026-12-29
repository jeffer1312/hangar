//! As correções da migração, cada uma num teste que falharia no comportamento do Python, e as
//! entradas lidas de arquivo (`.env`, `.claude.json`, `config.toml`, cabeçalho do agente) sob proptest.
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use hangar_registration::{Invocation, agents_install, claude_md_block, mcp_headers, mcp_register, toml_string};
use proptest::prelude::*;

const BLOCK: &str = "<!-- claude-pocket:sessoes-irmas:start -->\n# Sessões-irmãs (hangar)\n- novo\n<!-- claude-pocket:sessoes-irmas:end -->";

fn invocation(home: &Path, stdin: &str) -> Invocation {
    Invocation {
        home: home.to_path_buf(),
        home_arg: None,
        root: Some(home.join("inst")),
        vars: BTreeMap::new(),
        stdin: stdin.as_bytes().to_vec(),
        windows: false,
    }
}

fn run(runner: fn(&Invocation, &mut dyn std::io::Write, &mut dyn std::io::Write) -> u8, invocation: &Invocation) -> (u8, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = runner(invocation, &mut out, &mut err);
    (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn with_token(home: &Path, env: &str) {
    write(&home.join(".hangar/config/.env"), env);
}

/// L-30: sem a linha do token o script saía 1 sem dizer nada.
#[test]
fn headers_without_the_token_line_say_why() {
    let dir = tempfile::tempdir().unwrap();
    with_token(dir.path(), "CP_PORT=1\n");
    let (code, out, err) = run(mcp_headers::run, &invocation(dir.path(), ""));
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.starts_with("hangar-mcp-headers: CP_AUTH_TOKEN ausente em "), "{err}");
}

#[test]
fn headers_keep_the_session_key_before_the_cano_key() {
    let dir = tempfile::tempdir().unwrap();
    with_token(dir.path(), "CP_AUTH_TOKEN=t\n");
    let mut inv = invocation(dir.path(), "");
    inv.vars.insert("CP_SESSION_KEY".into(), String::new());
    inv.vars.insert("HANGAR_CANO_KEY".into(), "cano".into());
    inv.vars.insert("CP_SESSION_NAME".into(), "sessão".into());
    let (code, out, _) = run(mcp_headers::run, &inv);
    assert_eq!(code, 0);
    assert_eq!(out, "{\"Authorization\": \"Bearer t\", \"X-Hangar-Key\": \"cano\", \"X-Hangar-Session\": \"sess\\u00e3o\"}\n");
}

/// Um `"` no token não derruba o passo do Codex depois de gravar o Claude.
#[test]
fn token_with_quote_still_registers_codex_with_valid_toml() {
    let dir = tempfile::tempdir().unwrap();
    with_token(dir.path(), "CP_AUTH_TOKEN='a\"b\\c'\n");
    std::fs::create_dir_all(dir.path().join(".codex")).unwrap();
    let (code, _, err) = run(mcp_register::run, &invocation(dir.path(), ""));
    assert_eq!(code, 0, "{err}");
    let text = std::fs::read_to_string(dir.path().join(".codex/config.toml")).unwrap();
    let doc: toml::Table = toml::from_str(&text).unwrap();
    assert_eq!(doc["mcp_servers"]["hangar"]["http_headers"]["Authorization"].as_str(), Some("Bearer a\"b\\c"));
}

/// Com `CLAUDE_CONFIG_DIR` a conta padrão lê o `.claude.json` de dentro da pasta: ele recebe o MCP junto
/// com o `~/.claude.json`, e nasce com ele quando o CLI ainda não o criou. Com `--home` a variável é do
/// processo, não da casa, e fica de fora.
#[test]
fn the_file_the_default_account_reads_gets_the_mcp() {
    for (home_arg, exists) in [(false, true), (false, false), (true, true)] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        with_token(home, "CP_AUTH_TOKEN=t\n");
        if exists {
            write(&home.join(".claude/.claude.json"), "{\"oauthAccount\": {}}");
        } else {
            std::fs::create_dir_all(home.join(".claude")).unwrap();
        }
        let mut inv = invocation(home, "");
        inv.vars.insert("CLAUDE_CONFIG_DIR".into(), home.join(".claude").to_string_lossy().into_owned());
        if home_arg {
            inv.home_arg = Some(home.to_path_buf());
        }
        let (code, _, err) = run(mcp_register::run, &inv);
        assert_eq!(code, 0, "{err}");
        assert!(std::fs::read_to_string(home.join(".claude.json")).unwrap().contains("headersHelper"));
        let inner = std::fs::read_to_string(home.join(".claude/.claude.json")).unwrap_or_default();
        assert_eq!(inner.contains("headersHelper"), !home_arg, "home_arg={home_arg} exists={exists}: {inner}");
    }
}

/// Gravar não troca o link por um arquivo comum.
#[test]
fn linked_claude_json_and_codex_config_stay_links() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    with_token(home, "CP_AUTH_TOKEN=t\n");
    write(&home.join("dotfiles/claude.json"), "{}");
    write(&home.join("dotfiles/config.toml"), "a = 1\n");
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(home.join("dotfiles/claude.json"), home.join(".claude.json")).unwrap();
        std::os::unix::fs::symlink(home.join("dotfiles/config.toml"), home.join(".codex/config.toml")).unwrap();
        let (code, _, err) = run(mcp_register::run, &invocation(home, ""));
        assert_eq!(code, 0, "{err}");
        assert!(std::fs::symlink_metadata(home.join(".claude.json")).unwrap().file_type().is_symlink());
        assert!(std::fs::symlink_metadata(home.join(".codex/config.toml")).unwrap().file_type().is_symlink());
        assert!(std::fs::read_to_string(home.join("dotfiles/claude.json")).unwrap().contains("headersHelper"));
        assert!(std::fs::read_to_string(home.join("dotfiles/config.toml")).unwrap().starts_with("a = 1\n\n# >>> hangar: mcp\n"));
    }
}

/// O `settings.json` principal linkado continua link e com o modo dele (o Python o trocava por
/// arquivo 0644).
#[cfg(unix)]
#[test]
fn linked_settings_json_stays_a_link_with_its_mode() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    with_token(home, "CP_AUTH_TOKEN=t\n");
    let real = home.join("dotfiles/settings.json");
    write(&real, "{\"theme\": \"dark\"}");
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::os::unix::fs::symlink(&real, home.join(".claude/settings.json")).unwrap();
    let (code, _, err) = run(mcp_register::run, &invocation(home, ""));
    assert_eq!(code, 0, "{err}");
    assert!(std::fs::symlink_metadata(home.join(".claude/settings.json")).unwrap().file_type().is_symlink());
    assert!(std::fs::read_to_string(&real).unwrap().contains("mcp__hangar__send"));
    assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
}

/// A casa vem do USERPROFILE no Windows: o HOME=/c/Users/x do Git Bash viraria C:\c\Users\x.
#[test]
fn home_follows_the_account_rule() {
    let vars = BTreeMap::from([("HOME".to_owned(), "/c/Users/x".to_owned()), ("USERPROFILE".to_owned(), r"C:\Users\x".to_owned())]);
    let home = hangar_registration::home_of(&vars);
    if cfg!(windows) {
        assert_eq!(home, Path::new(r"C:\Users\x"));
    } else {
        assert_eq!(home, Path::new("/c/Users/x"));
    }
}

/// No Windows o Python em modo texto passava o CLAUDE.md inteiro a CRLF; agora o LF fica LF.
#[cfg(windows)]
#[test]
fn block_keeps_lf_on_windows() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(".claude/CLAUDE.md");
    write(&file, "antes\n<!-- claude-pocket:sessoes-irmas:start -->\nvelho\n<!-- claude-pocket:sessoes-irmas:end -->\ndepois\n");
    let (code, _, err) = run(claude_md_block::run, &invocation(dir.path(), BLOCK));
    assert_eq!(code, 0, "{err}");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains('\r'), "{text:?}");
    assert_eq!(text, format!("antes\n{BLOCK}\ndepois\n"));
}

/// `.codex-*.lock` e conta adicional vazia não recebem config.toml.
#[test]
fn lock_and_empty_codex_accounts_get_no_config() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    with_token(home, "CP_AUTH_TOKEN=t\n");
    std::fs::create_dir_all(home.join(".codex-x.lock")).unwrap();
    std::fs::create_dir_all(home.join(".codex-vazia")).unwrap();
    write(&home.join(".codex-cheia/auth.json"), "{}");
    let (code, _, err) = run(mcp_register::run, &invocation(home, ""));
    assert_eq!(code, 0, "{err}");
    assert!(!home.join(".codex-x.lock/config.toml").exists());
    assert!(!home.join(".codex-vazia/config.toml").exists());
    assert!(home.join(".codex-cheia/config.toml").exists());
}

/// O config.toml em CRLF não é reescrito em LF.
#[test]
fn codex_config_keeps_crlf() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    with_token(home, "CP_AUTH_TOKEN=t\n");
    write(&home.join(".codex/config.toml"), "model = \"x\"\r\n");
    run(mcp_register::run, &invocation(home, ""));
    let text = std::fs::read_to_string(home.join(".codex/config.toml")).unwrap();
    assert!(text.contains("# >>> hangar: mcp\r\n"), "{text:?}");
    assert!(!text.replace("\r\n", "").contains('\n'), "{text:?}");
}

/// Um config inventado como o Codex o deixa: as tabelas novas entram antes do comentário do fim.
fn swallowed(token: &str, end: &str) -> String {
    let block = mcp_register::codex_block("http://127.0.0.1:8765/mcp/", token);
    let (open, _) = block.split_once("# <<< hangar: mcp").unwrap();
    format!("model = \"m\"\n\n{open}\n# outro servidor\n[mcp_servers.hangar-computer-control]\ncommand = \"agente\"\n\n\
             [mcp_servers.hangar-computer-control.env]\nA = \"1\"\n\n[mcp_servers.hangar.tools.send]\napproval_mode = \"approve\"\n\n\
             [[hooks.lista]]\nn = [\n  [1, 2],\n]\n\n[hooks.state.\"a:b:0\"]\ntrusted_hash = \"x\"\n{end}")
}

fn without_the_hangar_server(text: &str) -> toml::Table {
    let mut doc: toml::Table = toml::from_str(text).unwrap();
    doc["mcp_servers"].as_table_mut().unwrap().remove("hangar");
    doc
}

fn register_codex(before: &str) -> (u8, String, String) {
    let dir = tempfile::tempdir().unwrap();
    with_token(dir.path(), "CP_AUTH_TOKEN=novo\n");
    let file = dir.path().join(".codex/config.toml");
    write(&file, before);
    let (code, _, err) = run(mcp_register::run, &invocation(dir.path(), ""));
    (code, std::fs::read_to_string(file).unwrap(), err)
}

/// Token novo troca só o servidor do Hangar; o que o Codex gravou entre os marcadores fica.
#[test]
fn codex_tables_inside_the_markers_survive_a_new_token() {
    for end in ["# <<< hangar: mcp\n", "# <<< hangar: mcp", ""] {
        for crlf in [false, true] {
            let mut before = swallowed("velho", end);
            if crlf { before = before.replace('\n', "\r\n"); }
            let (code, after, err) = register_codex(&before);
            assert_eq!(code, 0, "{err}");
            assert_eq!(without_the_hangar_server(&after), without_the_hangar_server(&before), "fim {end:?}, crlf {crlf}");
            let server = mcp_register::codex_hangar_server(&after).unwrap();
            assert_eq!(server["http_headers"]["Authorization"].as_str(), Some("Bearer novo"));
            assert_eq!(server["tools"]["send"]["approval_mode"].as_str(), Some("approve"));
            assert!(after.contains("# outro servidor"), "{after}");
            assert_eq!(after.contains("\r\n"), crlf);
            assert_eq!(register_codex(&after).1, after, "a segunda passada não muda nada");
        }
    }
}

/// Com o servidor do Hangar já certo, o arquivo não é regravado.
#[test]
fn codex_config_already_right_is_left_alone() {
    let before = swallowed("novo", "# <<< hangar: mcp\n");
    assert_eq!(register_codex(&before), (0, before, String::new()));
}

/// O servidor do Hangar escrito de outros jeitos também é trocado no lugar, e o que a pessoa pôs nele fica.
#[test]
fn codex_server_written_another_way_is_updated_in_place() {
    for before in [
        "[mcp_servers.\"hangar\"]\nurl = \"velha\"\nenabled = false\n\n  [mcp_servers.outro]\n  command = \"x\"\n",
        "[mcp_servers]\nhangar = { url = \"velha\", enabled = false }\noutro = { command = \"x\" }\n",
        "[mcp_servers.hangar]\ncommand = \"velho\"\nargs = [\"a\"]\nenv_vars = [\"X\"]\nbearer_token_env_var = \"Y\"\nenabled = false\n[mcp_servers.hangar.http_headers]\nAuthorization = \"velho\"\n[mcp_servers.outro]\ncommand = \"x\"\n",
    ] {
        let (code, after, err) = register_codex(before);
        assert_eq!(code, 0, "{err}");
        assert_eq!(without_the_hangar_server(&after), without_the_hangar_server(before), "{after}");
        let server = mcp_register::codex_hangar_server(&after).unwrap();
        assert_eq!(server["enabled"].as_bool(), Some(false));
        assert_eq!(server["http_headers"]["Authorization"].as_str(), Some("Bearer novo"));
        for key in ["command", "args", "env_vars", "bearer_token_env_var"] {
            assert!(!server.contains_key(key), "{after}");
        }
    }
}

/// O servidor duplicado derruba o arquivo no Codex: volta a ser TOML, com as tabelas alheias dos marcadores.
#[test]
fn codex_config_with_the_server_twice_is_repaired_without_losing_the_rest() {
    let before = format!("[mcp_servers.\"hangar\"]\nurl = \"velha\"\n  [mcp_servers.recuado]\n  command = \"y\"\n\n{}", swallowed("velho", "# <<< hangar: mcp\n"));
    let (code, after, err) = register_codex(&before);
    assert_eq!(code, 0, "{err}");
    let doc = without_the_hangar_server(&after);
    assert_eq!(doc["mcp_servers"]["recuado"]["command"].as_str(), Some("y"));
    assert_eq!(doc["mcp_servers"]["hangar-computer-control"]["env"]["A"].as_str(), Some("1"));
    assert_eq!(doc["hooks"]["state"]["a:b:0"]["trusted_hash"].as_str(), Some("x"));
}

/// Texto de outra configuração que parece a seção do Hangar: erro, e o arquivo fica como estava.
#[test]
fn codex_config_that_would_lose_something_is_not_written() {
    let before = "[mcp_servers.outro]\ntexto = \"\"\"\n[mcp_servers.hangar]\nfica\n\"\"\"\n";
    let (code, after, err) = register_codex(before);
    assert_eq!((code, after.as_str()), (1, before));
    assert!(err.contains("nada foi gravado"), "{err}");
}

/// Pasta do Codex sem escrita é `erro:`, e as outras seguem.
#[cfg(unix)]
#[test]
fn codex_dir_without_write_is_an_error_line_and_the_rest_continues() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    with_token(home, "CP_AUTH_TOKEN=t\n");
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    write(&home.join(".codex-b/config.toml"), "");
    std::fs::set_permissions(home.join(".codex"), std::fs::Permissions::from_mode(0o555)).unwrap();
    let (code, _, err) = run(mcp_register::run, &invocation(home, ""));
    std::fs::set_permissions(home.join(".codex"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(code, 1);
    assert!(err.contains("/.codex/config.toml: MCP hangar não registrado: [Errno 13]"), "{err}");
    assert!(!err.contains("Traceback"));
    assert!(std::fs::read_to_string(home.join(".codex-b/config.toml")).unwrap().contains("# >>> hangar: mcp"));
}

/// A conta com `.claude.json` cortado e o settings ilegível seguem saindo 0, como antes,
/// mas as linhas dizem `erro:` para o instalador contar a pendência; nada é gravado neles.
#[test]
fn skipped_account_files_are_error_lines_and_stay_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    with_token(home, "CP_AUTH_TOKEN=t\n");
    write(&home.join(".claude.json"), "{\"mcpServers\": {");
    write(&home.join(".claude/settings.json"), "{\"permissions\": ");
    let (code, _, err) = run(mcp_register::run, &invocation(home, ""));
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("erro: ") && err.contains(".claude.json não é JSON válido — pulado"), "{err}");
    assert!(err.contains("erro: ") && err.contains("settings.json ilegível"), "{err}");
    assert!(!err.contains("aviso: "), "{err}");
    assert_eq!(std::fs::read_to_string(home.join(".claude.json")).unwrap(), "{\"mcpServers\": {");
    assert_eq!(std::fs::read_to_string(home.join(".claude/settings.json")).unwrap(), "{\"permissions\": ");
}

/// Início sem fim deixa o arquivo igual e não diz ATUALIZADO.
#[test]
fn block_start_without_end_leaves_the_file_and_fails() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(".claude/CLAUDE.md");
    let before = "antes\n<!-- claude-pocket:sessoes-irmas:start -->\nmeio\n";
    write(&file, before);
    let (code, out, err) = run(claude_md_block::run, &invocation(dir.path(), BLOCK));
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.starts_with("aviso: "), "{err}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
}

/// O CLAUDE.md global é gravado por temporário + rename. Quando o
/// temporário não pode ser escrito (aqui, um diretório no lugar dele), a troca falha com `erro:` e o
/// arquivo do usuário fica inteiro, na troca e no acréscimo.
#[test]
fn block_write_failure_leaves_the_global_claude_md_whole() {
    for before in ["antes\n<!-- claude-pocket:sessoes-irmas:start -->\nvelho\n<!-- claude-pocket:sessoes-irmas:end -->\ndepois\n", "só texto do usuário\n"] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(".claude/CLAUDE.md");
        write(&file, before);
        std::fs::create_dir_all(dir.path().join(".claude/CLAUDE.md.hangar-novo")).unwrap();
        let (code, out, err) = run(claude_md_block::run, &invocation(dir.path(), BLOCK));
        assert_eq!((code, out.as_str()), (1, ""), "{err}");
        assert!(err.starts_with("erro: não consegui gravar "), "{err}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    }
}

/// O bloco trocado num CLAUDE.md em CRLF continua em CRLF.
#[test]
fn block_keeps_crlf_when_replacing_and_appending() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(".claude/CLAUDE.md");
    write(&file, "a\r\n<!-- claude-pocket:sessoes-irmas:start -->\r\nvelho\r\n<!-- claude-pocket:sessoes-irmas:end -->\r\nb\r\n");
    let (code, out, _) = run(claude_md_block::run, &invocation(dir.path(), &format!("{BLOCK}\n")));
    assert_eq!(code, 0);
    assert!(out.contains("ATUALIZADO"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("a\r\n{}\r\nb\r\n", BLOCK.replace('\n', "\r\n")));
    write(&file, "x\r\n");
    run(claude_md_block::run, &invocation(dir.path(), BLOCK));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("x\r\n\r\n{}\r\n", BLOCK.replace('\n', "\r\n")));
}

#[test]
fn block_without_text_on_stdin_writes_the_built_in_block() {
    let dir = tempfile::tempdir().unwrap();
    let (code, _, err) = run(claude_md_block::run, &invocation(dir.path(), "\n"));
    assert_eq!(code, 0, "{err}");
    let text = std::fs::read_to_string(dir.path().join(".claude/CLAUDE.md")).unwrap();
    assert!(text.contains(claude_md_block::START) && text.contains(claude_md_block::END), "{text}");
}

/// A subida só troca bloco já marcado: sem marca, nem cria nem acrescenta.
#[test]
fn refresh_replaces_an_old_block_and_leaves_unmarked_files() {
    let dir = tempfile::tempdir().unwrap();
    claude_md_block::refresh(dir.path()).unwrap();
    assert!(!dir.path().join(".claude").exists());
    let file = dir.path().join(".claude/CLAUDE.md");
    write(&file, "# Sessões-irmãs escrita à mão\n");
    claude_md_block::refresh(dir.path()).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "# Sessões-irmãs escrita à mão\n");
    write(&file, "antes\n<!-- claude-pocket:sessoes-irmas:start -->\nvelho\n<!-- claude-pocket:sessoes-irmas:end -->\ndepois\n");
    claude_md_block::refresh(dir.path()).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text, format!("antes\n{}\ndepois\n", claude_md_block::BLOCK.trim_end()));
}

/// O DEL sai escapado: cru, o Codex descartaria o arquivo do agente.
#[test]
fn agent_toml_escapes_del_and_parses() {
    let agent = agents_install::codex_agent("n", "d", "DEL[\u{7f}] ctrl[\u{1}] \"\"\" \\ 🚀\n");
    let doc: toml::Table = toml::from_str(&agent).unwrap();
    assert_eq!(doc["developer_instructions"].as_str(), Some("DEL[\u{7f}] ctrl[\u{1}] \"\"\" \\ 🚀\n"));
    assert!(agent.contains("\\u007f"));
}

/// Destino que é pasta vira frase, não traceback que derruba o instalador.
#[test]
fn agent_destination_that_is_a_directory_is_an_error_line() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    write(&home.join("inst/skills/s/agents/a.md"), "---\nname: a\n---\ncorpo\n");
    std::fs::create_dir_all(home.join(".claude/agents/a.md")).unwrap();
    let (code, _, err) = run(agents_install::run, &invocation(home, ""));
    assert_eq!(code, 1);
    assert!(err.starts_with("erro: ") && err.contains("agente a não instalado"), "{err}");
}

#[test]
fn settings_gains_only_the_missing_permissions_in_order() {
    let mut data = serde_json::json!({"permissions": {"allow": ["x", "mcp__hangar__group"]}});
    assert_eq!(mcp_register::with_permissions(&mut data), Some(true));
    assert_eq!(data["permissions"]["allow"], serde_json::json!(["x", "mcp__hangar__group", "mcp__hangar__send",
        "mcp__hangar__sessions", "mcp__hangar__who_am_i"]));
    assert_eq!(mcp_register::with_permissions(&mut data), Some(false));
    assert_eq!(mcp_register::with_permissions(&mut serde_json::json!({"permissions": []})), None);
}

/// Linhas de config.toml, com os marcadores do bloco em qualquer ordem.
fn toml_line() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("[mcp_servers.hangar]".to_owned()),
        Just("[mcp_servers.hangar.http_headers]".to_owned()),
        Just("[mcp_servers.node_repl]".to_owned()),
        Just("# >>> hangar: mcp".to_owned()),
        Just("# <<< hangar: mcp".to_owned()),
        Just("url = \"x\"".to_owned()),
        Just(String::new()),
        "[a-z]{1,5} = [0-9]{1,3}",
        "[a-z =\"\\[\\]]{0,20}",
    ]
}

proptest! {
    /// Qualquer texto vira uma string TOML que volta igual.
    #[test]
    fn toml_string_round_trips(text in any::<String>()) {
        let doc: toml::Table = toml::from_str(&format!("k = {}", toml_string(&text))).unwrap();
        prop_assert_eq!(doc["k"].as_str(), Some(text.as_str()));
    }

    /// Uma segunda passada não muda nada, e TOML válido continua válido, com o servidor do Hangar.
    #[test]
    fn codex_config_is_idempotent(lines in proptest::collection::vec(toml_line(), 0..12), newline in any::<bool>()) {
        let mut text = lines.join("\n");
        if newline { text.push('\n'); }
        let block = mcp_register::codex_block("http://127.0.0.1:8765/mcp/", "t");
        let once = mcp_register::codex_config(&text, &block);
        prop_assert_eq!(mcp_register::codex_config(&once, &block), once.clone());
        if toml::from_str::<toml::Table>(&text).is_ok() {
            let server = mcp_register::codex_hangar_server(&once).unwrap();
            prop_assert_eq!(server["url"].as_str(), Some("http://127.0.0.1:8765/mcp/"));
        }
    }

    /// O cabeçalho do agente nunca derruba o instalador, e o nome escrito volta.
    #[test]
    fn front_matter_reads_the_name(name in "[a-z][a-z0-9-]{0,12}", body in "(.|\n){0,40}") {
        let (fields, rest) = agents_install::front_matter(&format!("---\nname: {name}\n---\n{body}"));
        prop_assert_eq!(fields.get("name").map(String::as_str), Some(name.as_str()));
        prop_assert_eq!(rest, body.trim_start_matches('\n'));
    }

    /// Qualquer config.toml, marcadores incluídos: o resultado termina no bloco.
    #[test]
    fn codex_config_ends_with_the_block(text in any::<String>()) {
        let block = mcp_register::codex_block("http://127.0.0.1:8765/mcp/", "t");
        let updated = mcp_register::codex_config(&text, &block);
        prop_assert!(updated == text || updated.ends_with(&block));
    }

    #[test]
    fn front_matter_never_panics(text in any::<String>()) {
        let _ = agents_install::front_matter(&text);
    }

    /// Qualquer `.env` dá a linha JSON ou a frase da falta do token.
    #[test]
    fn headers_from_any_env(env in any::<String>()) {
        let dir = tempfile::tempdir().unwrap();
        with_token(dir.path(), &env);
        let (code, out, err) = run(mcp_headers::run, &invocation(dir.path(), ""));
        if code == 0 {
            let value: serde_json::Value = serde_json::from_str(out.trim_end()).unwrap();
            prop_assert!(value["Authorization"].as_str().unwrap().starts_with("Bearer "));
        } else {
            prop_assert!(err.starts_with("hangar-mcp-headers: "), "{}", err);
        }
    }

    /// Qualquer `.claude.json` válido: objeto ganha a entrada, o resto é aviso ou erro com código.
    #[test]
    fn claude_json_of_any_shape(value in json_value()) {
        let dir = tempfile::tempdir().unwrap();
        with_token(dir.path(), "CP_AUTH_TOKEN=t\n");
        write(&dir.path().join(".claude.json"), &value.to_string());
        let (code, _, err) = run(mcp_register::run, &invocation(dir.path(), ""));
        let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.path().join(".claude.json")).unwrap()).unwrap();
        let entry_ok = value.as_object().is_some_and(|map| map.get("mcpServers").is_none_or(serde_json::Value::is_object));
        if entry_ok {
            prop_assert_eq!(code, 0, "{}", err);
            prop_assert_eq!(after["mcpServers"]["hangar"]["timeout"].as_u64(), Some(900_000));
        } else {
            prop_assert_eq!(code, 1);
            prop_assert_eq!(after, value);
        }
    }
}

fn json_value() -> impl Strategy<Value = serde_json::Value> {
    use serde_json::json;
    let leaf = prop_oneof![
        Just(serde_json::Value::Null),
        any::<bool>().prop_map(|b| json!(b)),
        any::<i64>().prop_map(|n| json!(n)),
        "[a-zA-Zçã🚀 ]{0,8}".prop_map(|s| json!(s)),
    ];
    leaf.prop_recursive(3, 16, 4, |inner| prop_oneof![
        proptest::collection::vec(inner.clone(), 0..4).prop_map(serde_json::Value::Array),
        proptest::collection::btree_map("[a-zA-Z]{1,6}", inner, 0..4)
            .prop_map(|map| serde_json::Value::Object(map.into_iter().collect())),
    ])
}


/// O `agy` só ganha o MCP onde já foi usado, pelo lançador estável do `mcp-stdio`, com o prazo do cofre e as
/// liberações do recado; os servidores e as escolhas da pessoa ficam.
#[test]
fn agy_gets_the_stdio_bridge_only_where_it_was_used() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    with_token(home, "CP_AUTH_TOKEN=t\n");
    let (code, _, err) = run(mcp_register::run, &invocation(home, ""));
    assert_eq!(code, 0, "{err}");
    assert!(!home.join(".gemini").exists(), "sem uso do agy nada nasce");
    std::fs::create_dir_all(home.join(".gemini/antigravity-cli")).unwrap();
    write(&home.join(".gemini/config/mcp_config.json"), "");
    let (code, out, err) = run(mcp_register::run, &invocation(home, ""));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("mcp_config.json"), "{out}");
    let config: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(home.join(".gemini/config/mcp_config.json")).unwrap()).unwrap();
    let entry = &config["mcpServers"]["hangar"];
    assert_eq!(entry["command"], home.join(".local").join("bin").join("hangar-mcp-stdio").to_string_lossy().as_ref());
    assert_eq!(entry["args"], serde_json::json!([]));
    assert_eq!(entry["timeoutSeconds"], 900);
    let settings: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(home.join(".gemini/antigravity-cli/settings.json")).unwrap()).unwrap();
    let allowed = settings["permissions"]["allow"].as_array().unwrap();
    assert!(allowed.contains(&serde_json::json!("mcp(hangar/send)")) && allowed.contains(&serde_json::json!("command(hangar-send --list)")));
    let (code, out, _) = run(mcp_register::run, &invocation(home, ""));
    assert_eq!(code, 0);
    assert!(!out.contains(".gemini"), "segunda vez não regrava: {out}");
}

#[test]
fn agy_keeps_the_servers_and_choices_of_the_person() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    with_token(home, "CP_AUTH_TOKEN=t\n");
    std::fs::create_dir_all(home.join(".gemini/antigravity-cli")).unwrap();
    write(&home.join(".gemini/config/mcp_config.json"),
        r#"{"mcpServers":{"fs":{"command":"npx","args":["-y","x"]},"hangar":{"serverUrl":"http://127.0.0.1:8765/mcp/","headers":{"A":"b"},"disabled":true}}}"#);
    let mut inv = invocation(home, "");
    inv.windows = true;
    let (code, _, err) = run(mcp_register::run, &inv);
    assert_eq!(code, 0, "{err}");
    let config: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(home.join(".gemini/config/mcp_config.json")).unwrap()).unwrap();
    assert_eq!(config["mcpServers"]["fs"]["command"], "npx");
    let entry = &config["mcpServers"]["hangar"];
    assert!(entry["command"].as_str().unwrap().ends_with("hangar-mcp-stdio.cmd"), "{entry}");
    assert_eq!(entry["disabled"], true, "desligado pela pessoa continua desligado");
    assert!(entry.get("serverUrl").is_none() && entry.get("headers").is_none(), "o transporte HTTP antigo sai: {entry}");
}

#[test]
fn agy_with_a_broken_config_is_skipped_and_the_others_still_register() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    with_token(home, "CP_AUTH_TOKEN=t\n");
    std::fs::create_dir_all(home.join(".gemini/antigravity-cli")).unwrap();
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    write(&home.join(".gemini/config/mcp_config.json"), "{ quebrado");
    let (code, _, err) = run(mcp_register::run, &invocation(home, ""));
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("mcp_config.json não é JSON válido — pulado"), "{err}");
    assert_eq!(std::fs::read_to_string(home.join(".gemini/config/mcp_config.json")).unwrap(), "{ quebrado");
    assert!(std::fs::read_to_string(home.join(".codex/config.toml")).unwrap().contains("[mcp_servers.hangar]"));
}

/// O servidor subindo grava o `.claude.json` e o `settings.json` com a trava do Claude Code: com a trava de
/// outro, o registro não grava por cima e sai com `erro:` sem esperar a do instalador (prazo zero:
/// uma tentativa só); livre, grava e não deixa trava.
#[test]
fn register_respects_the_claude_code_lock_and_leaves_none() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    with_token(home, "CP_AUTH_TOKEN=t\n");
    let files = [home.join(".claude.json"), home.join(".claude").join("settings.json")];
    for file in &files {
        write(file, "{}");
    }
    let inv = invocation(home, "");
    let register = || {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = mcp_register::run_with_lock_wait(&inv, &mut out, &mut err, Duration::ZERO);
        (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
    };
    let held = files.clone().map(|file| hangar_core::config_lock::lock_config(&file).unwrap());
    let (code, out, err) = register();
    assert_eq!(code, 1, "{err}");
    assert!(out.contains("MCP hangar em") && !out.contains(".claude"), "o OpenCode segue independente: {out}");
    let busy = hangar_core::config_lock::BUSY;
    assert!(err.contains(&format!("erro: {}: MCP hangar não registrado: {busy}\n", files[0].display())), "{err}");
    assert!(err.contains(&format!("erro: {}: liberação do recado não gravada: {busy}\n", files[1].display())), "{err}");
    for file in &files {
        assert_eq!(std::fs::read_to_string(file).unwrap(), "{}", "gravou com a trava de outro: {}", file.display());
    }
    drop(held);
    let (code, _, err) = register();
    assert_eq!(code, 0, "{err}");
    assert!(std::fs::read_to_string(&files[0]).unwrap().contains("headersHelper"));
    assert!(std::fs::read_to_string(&files[1]).unwrap().contains("mcp__hangar__send"));
    for file in &files {
        assert!(!hangar_core::config_lock::lock_path(file).exists(), "trava ficou: {}", file.display());
    }
}

/// O MCP do Hangar entra no `mcp.servers` do OpenCode como local (o `hangar-mcp-stdio` lê o token do
/// `.env`), incluindo em `opencode.jsonc`, sem perder os outros servidores nem as escolhas da pessoa.
#[test]
fn opencode_gets_the_local_bridge_and_keeps_jsonc_choices() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    with_token(home, "CP_AUTH_TOKEN=t\n");
    let file = home.join(".config/opencode/opencode.jsonc");
    write(&file, "{\n  \"theme\": \"escuro\",\n  \"mcp\": {\"servers\": {\"outro\": {\"type\": \"local\", \"command\": [\"x\"]}, \"hangar\": {\"type\": \"remote\", \"url\": \"http://velho\", \"headers\": {\"A\": \"b\"}, \"disabled\": true,},},},\n}\n");
    let (code, out, err) = run(mcp_register::run, &invocation(home, ""));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("MCP hangar em"), "{out}");
    let text = std::fs::read_to_string(&file).unwrap();
    let data: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(data["theme"], "escuro");
    assert_eq!(data["mcp"]["servers"]["outro"]["command"], serde_json::json!(["x"]));
    let entry = &data["mcp"]["servers"]["hangar"];
    assert_eq!(entry["type"], "local");
    assert_eq!(entry["command"], serde_json::json!([home.join(".local").join("bin").join("hangar-mcp-stdio").to_string_lossy()]));
    assert_eq!(entry["disabled"], true, "desligado pela pessoa continua desligado");
    assert!(entry.get("url").is_none() && entry.get("headers").is_none(), "{entry}");
    let before = std::fs::read(&file).unwrap();
    let (code, out, err) = run(mcp_register::run, &invocation(home, ""));
    assert_eq!(code, 0, "{err}");
    assert!(!out.contains("opencode"), "segunda vez não regrava: {out}");
    assert_eq!(std::fs::read(&file).unwrap(), before);
}

#[test]
fn opencode_jsonc_with_comments_is_skipped_with_manual_instructions() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    with_token(home, "CP_AUTH_TOKEN=t\n");
    let file = home.join(".config/opencode/opencode.jsonc");
    write(&file, "{\n  // meu tema\n  \"theme\": \"escuro\"\n}\n");
    let before = std::fs::read(&file).unwrap();
    let (code, out, err) = run(mcp_register::run, &invocation(home, ""));
    assert_eq!(code, 0, "{err}");
    assert!(err.starts_with("erro:"), "{err}");
    assert!(err.contains("comentários JSONC") && err.contains("mcp.servers"), "{err}");
    assert!(err.contains("\"hangar\"") && err.contains("\"command\""), "o JSON pronto para colar: {err}");
    assert!(!out.contains("opencode"), "{out}");
    assert_eq!(std::fs::read(&file).unwrap(), before, "comentários não somem");
    assert!(std::fs::read_to_string(home.join(".claude.json")).unwrap().contains("headersHelper"));
    // Com a entrada já certa, o arquivo com comentários não vira erro em toda passada.
    let correct = serde_json::json!({"mcp":{"servers":{"hangar":{"type":"local",
        "command":[home.join(".local").join("bin").join("hangar-mcp-stdio").to_string_lossy()]}}}});
    let with_comment = format!("// meu tema\n{}\n", serde_json::to_string_pretty(&correct).unwrap());
    write(&file, &with_comment);
    let (code, out, err) = run(mcp_register::run, &invocation(home, ""));
    assert_eq!(code, 0, "{err}");
    assert!(err.is_empty(), "{err}");
    assert!(!out.contains("opencode.jsonc"), "não regrava o que já está igual: {out}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), with_comment);
}

/// OpenCode antigo não aceita `mcp.servers`: fica o aviso, o Claude registra e o comando sai 0.
#[test]
#[cfg(unix)]
fn opencode_before_mcp_servers_is_skipped_with_warning() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    with_token(home, "CP_AUTH_TOKEN=t\n");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let script = bin.join("opencode");
    std::fs::write(&script, "#!/bin/sh\necho 'opencode v1.18.10'\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let file = home.join(".config/opencode/opencode.json");
    write(&file, "{\"tema\":\"ação\"}");
    let before = std::fs::read(&file).unwrap();
    let mut inv = invocation(home, "");
    inv.vars.insert("PATH".into(), bin.to_string_lossy().into_owned());
    let (code, out, err) = run(mcp_register::run, &inv);
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("OpenCode 1.18.10 é antigo") && err.contains("mcp.servers"), "{err}");
    assert!(!out.contains("opencode"), "{out}");
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert!(std::fs::read_to_string(home.join(".claude.json")).unwrap().contains("headersHelper"));
}

/// Falha do OpenCode (aqui `mcp` não é objeto) vira pendência na linha `erro:`, mas o comando sai 0
/// para não desfazer atualização; o Claude continua registrado.
#[test]
fn opencode_failure_does_not_fail_the_command() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    with_token(home, "CP_AUTH_TOKEN=t\n");
    let file = home.join(".config/opencode/opencode.json");
    write(&file, "{\"mcp\":[]}");
    let before = std::fs::read(&file).unwrap();
    let (code, _, err) = run(mcp_register::run, &invocation(home, ""));
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("erro:") && err.contains("MCP hangar não registrado"), "{err}");
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert!(std::fs::read_to_string(home.join(".claude.json")).unwrap().contains("headersHelper"));
}

/// `XDG_CONFIG_HOME` e `OPENCODE_CONFIG_DIR` mudam a pasta global; `--home` ignora as variáveis do processo.
#[test]
fn opencode_config_follows_the_config_dir_and_home_arg_ignores_it() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let xdg = dir.path().join("xdg");
    std::fs::create_dir_all(&home).unwrap();
    with_token(&home, "CP_AUTH_TOKEN=t\n");
    write(&xdg.join("opencode/opencode.json"), "{\"mcp\":{\"servers\":{}}}");
    let mut inv = invocation(&home, "");
    inv.vars.insert("XDG_CONFIG_HOME".into(), xdg.to_string_lossy().into_owned());
    let (code, _, err) = run(mcp_register::run, &inv);
    assert_eq!(code, 0, "{err}");
    let data: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(xdg.join("opencode/opencode.json")).unwrap()).unwrap();
    assert_eq!(data["mcp"]["servers"]["hangar"]["type"], "local");
    assert!(!home.join(".config/opencode/opencode.json").exists());

    let other = dir.path().join("outra");
    std::fs::create_dir_all(&other).unwrap();
    with_token(&other, "CP_AUTH_TOKEN=t\n");
    let mut inv = invocation(&other, "");
    inv.home_arg = Some(other.clone());
    inv.vars.insert("XDG_CONFIG_HOME".into(), xdg.to_string_lossy().into_owned());
    let (code, _, err) = run(mcp_register::run, &inv);
    assert_eq!(code, 0, "{err}");
    assert!(other.join(".config/opencode/opencode.json").is_file());
}

/// OpenCode com JSONC quebrado é pulado com aviso; os outros agentes continuam.
#[test]
fn opencode_broken_jsonc_is_skipped_and_the_others_still_register() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    with_token(home, "CP_AUTH_TOKEN=t\n");
    write(&home.join(".config/opencode/opencode.jsonc"), "{ quebrado");
    let (code, _, err) = run(mcp_register::run, &invocation(home, ""));
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("opencode.jsonc não é JSONC válido — pulado"), "{err}");
    assert_eq!(std::fs::read_to_string(home.join(".config/opencode/opencode.jsonc")).unwrap(), "{ quebrado");
    assert!(std::fs::read_to_string(home.join(".claude.json")).unwrap().contains("headersHelper"));
}
