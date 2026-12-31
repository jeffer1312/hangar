//! Comando e ambiente do `codex app-server --stdio` que o Rust sobe no cano, sem perguntar ao Python:
//! port de `sem_terminal.argv`/`_ambiente` e do ramo Codex de `runtime_policy.launch_env`.
//! O ambiente é segredo: sai daqui só para o `process::spawn`, nunca para log nem disco.
//! Bloqueante (lê o arquivo da sessão e a configuração): chamar fora do runtime (`spawn_blocking`).
pub mod recall;

use super::{codex_sidecar,protocol::RuntimeError};
use crate::accounts::{AccountService,Provider,environment::AccountEnvironment,preparation::PREPARED_MARKER};
use hangar_codex::permission::MODES;
pub use hangar_codex::permission::{least,mode_of,policy_of};
pub use hangar_core::account_env::runtime_config;
use serde_json::{Value,json};
use std::collections::BTreeMap;
use std::path::Path;

/// `MODO_PADRAO`: o que a abertura grava (`null`) quando ninguém escolheu modo.
const DEFAULT_MODE:usize = 2;

const JEV_MARK:&str = "HANGAR_JEV";
/// O auxiliar que o ambiente do servidor pode trazer, com a chave do provedor: sai antes do Jev da sessão,
/// porque quem fala com o auxiliar é o proxy, e o `JEV_TEXTO_*` posto venceria o `JEV_AUX_*` dele.
pub const STALE_AUX_VARS:[&str;7] = ["JEV_TEXTO_BASE_URL","JEV_TEXTO_API_KEY","JEV_TEXTO_MODELO","JEV_AUX_BASE_URL","JEV_AUX_API_KEY","JEV_AUX_MODELO","JEV_AUX_ESFORCO"];
/// Da supervisão do servidor e diferentes a cada subida: na impressão do pool, a sessão nova não dividiria o
/// app-server que sobreviveu à subida anterior. O Codex não as usa.
const PER_BOOT_VARS:[&str;11] = ["HANGAR_LAUNCHER_PID","INVOCATION_ID","JOURNAL_STREAM","NOTIFY_SOCKET","LISTEN_PID","LISTEN_FDS",
    "LISTEN_FDNAMES","WATCHDOG_PID","WATCHDOG_USEC","MANAGERPID","SYSTEMD_EXEC_PID"];

/// O comando e o ambiente da subida do Codex sem terminal.
#[derive(Debug)]
pub struct Launch { pub program:Vec<String>, pub env:BTreeMap<String,String> }

fn refused(code:&str,message:&str) -> RuntimeError { RuntimeError::new(code,message) }

/// Modo gravado no sidecar sem terminal. Ausente é o padrão que a abertura escolheu; texto fora da
/// lista é sidecar estragado e recusa: adivinhar aqui poderia abrir a sessão em Full Access.
pub fn stored_mode(meta:&Value) -> Result<&'static str,RuntimeError> { stored(meta).map(|&(name,..)|name) }

fn stored(meta:&Value) -> Result<&'static (&'static str,&'static str,&'static str),RuntimeError> {
    let wanted = match &meta["permission_mode"] {
        Value::Null=>return Ok(&MODES[DEFAULT_MODE]),
        Value::String(mode)=>mode.trim(),
        _=>return Err(refused("launch_permission_mode","modo de permissão do sidecar não é texto")),
    };
    MODES.iter().find(|(name,..)|name.eq_ignore_ascii_case(wanted)).ok_or_else(||refused("launch_permission_mode",
        &format!("modo de permissão desconhecido no sidecar: {wanted:?}; a sessão não foi aberta")))
}

/// `politica` sobre o modo gravado.
fn policy(meta:&Value) -> Result<(&'static str,&'static str),RuntimeError> {
    let &(_,approval,sandbox) = stored(meta)?;
    Ok((approval,sandbox))
}

/// `sem_terminal.argv`, com `tool_output_override` e `service_tier_override`.
pub fn argv(meta:&Value) -> Result<Vec<String>,RuntimeError> {
    let (approval,sandbox) = policy(meta)?;
    let mut argv:Vec<String> = vec!["codex".into(),"app-server".into(),"--stdio".into(),
        "-c".into(),format!("sandbox_mode=\"{sandbox}\""),"-c".into(),format!("approval_policy=\"{approval}\"")];
    match &meta["tool_output_token_limit"] {
        Value::Null=>{},
        Value::Number(limit) if limit.as_u64().is_some_and(|limit|limit > 0)=>argv.extend(["-c".into(),format!("tool_output_token_limit={limit}")]),
        _=>return Err(refused("launch_tool_output_limit","limite de resultado de ferramenta inválido")),
    }
    match &meta["service_tier"] {
        Value::Null=>{},
        // ponytail: `json.dumps` escapa não-ASCII e o serde não; os valores de Fast são ASCII.
        tier=>argv.extend(["-c".into(),format!("service_tier={tier}")]),
    }
    Ok(argv)
}

/// Regra do destino do Jev; muda junto com as outras cópias, listadas em docs/decisoes/plataforma.md ("Uma configuração do Jev…").
fn jev_destination(key:&str,endpoint:&str,model:&str) -> (String,String) {
    let (endpoint,model) = (endpoint.trim(),model.trim());
    let or = |value:&str,fallback:&str|if value.is_empty() { fallback.to_owned() } else { value.to_owned() };
    if endpoint.contains("openrouter.ai") || (endpoint.is_empty() && key.trim().starts_with("sk-or-")) {
        let mut model = or(model,"~typesafe/jev-latest");
        if model.starts_with("typesafe/") && model.ends_with("-latest") { model.insert(0,'~'); }
        return (or(endpoint,"https://openrouter.ai/api/alpha/decisions"),model);
    }
    (or(endpoint,"https://api.typesafe.ai/v1/systemone"),or(model,"jev-latest"))
}

/// `runtime_config.env_jev`: o marcador vai sempre; chave e destino só com o recurso ligado nesta
/// sessão, relidos da configuração agora, nunca copiados do processo que morre. O auxiliar vai pelo
/// proxy do servidor (`jev_aux::session_env`).
pub fn jev_env(on:bool,config:&Value,proxy:Option<&hangar_jev_aux_usage::ProxyAccess>) -> BTreeMap<String,String> {
    let mut env = BTreeMap::from([(JEV_MARK.to_owned(),(if on { "on" } else { "off" }).to_owned())]);
    if !on { return env; }
    let text = |field:&str|config[field].as_str().map(str::trim).filter(|value|!value.is_empty()).map(str::to_owned);
    if let Some(key) = text("jev_api_key") {
        let (endpoint,model) = jev_destination(&key,&text("jev_endpoint").unwrap_or_default(),&text("jev_model").unwrap_or_default());
        env.extend([("TYPESAFE_API_KEY".to_owned(),key),("JEV_ENDPOINT".to_owned(),endpoint),("JEV_MODEL".to_owned(),model)]);
    }
    env.extend(crate::jev_aux::session::session_env(config,proxy));
    if let Some(command) = text("jev_texto_cmd") { env.insert("JEV_TEXTO_CMD".to_owned(),command); }
    env
}

/// `sem_terminal._ambiente`: conta resolvida pelo id (apagada depois da criação falha aqui, com o
/// código), sem o pane do operador, com a chave da sessão e o Jev da escolha de abertura.
pub fn environment(base:&AccountEnvironment,meta:&Value,config:&Value) -> Result<BTreeMap<String,String>,RuntimeError> {
    let field = move |name:&str|meta[name].as_str().filter(|value|!value.is_empty()).ok_or_else(||refused("launch_meta",&format!("sidecar sem `{name}`")));
    let (name,key) = (field("name")?,field("key")?);
    let id = match &meta["codex_account"] {
        Value::Null=>"default",
        Value::String(id) if id.is_empty()=>"default",
        Value::String(id)=>id.as_str(),
        _=>return Err(refused("codex_account_invalid_name","conta Codex do sidecar não é texto")),
    };
    let account = AccountService::new(base.clone()).resolve(Provider::Codex,id)
        .map_err(|error|refused(error.code,&format!("conta Codex indisponível: {}",error.code)))?;
    let mut env = base.codex(&account);
    // Backend subido de dentro de um tmux passaria o pane do operador para o processo.
    env.remove("TMUX");
    env.remove("TMUX_PANE");
    env.insert("CP_SESSION_NAME".into(),name.into());
    env.insert("CP_SESSION_KEY".into(),key.into());
    env.insert("HANGAR_CANO_KEY".into(),key.into());
    env.insert("HANGAR_CANO_OWNER".into(),base.home.to_string_lossy().into_owned());
    for var in STALE_AUX_VARS { env.remove(var); }
    let proxy = hangar_jev_aux_usage::ProxyAccess::from_env(|key|base.base.get(key).cloned());
    // ponytail: `jev` é gravado como booleano; o `bool()` do Python aceitaria qualquer verdadeiro.
    env.extend(jev_env(meta["jev"].as_bool() == Some(true),config,proxy.as_ref()));
    Ok(env)
}

/// `runtime_policy.launch_env` do Codex. O sidecar da mesma chave vence o `meta` da abertura: o modo
/// trocado depois de abrir só está nele. O `codex` sai sem resolver: o `process::spawn` o acha pelo
/// PATH deste ambiente, com a mesma regra do `shutil.which`.
pub fn launch_env(base:&AccountEnvironment,sidecar_dir:&Path,meta:&Value) -> Result<Launch,RuntimeError> {
    let meta = merged_meta(sidecar_dir,meta);
    let config = runtime_config(base);
    let env = environment(base,&meta,&config)?;
    let mut program = argv(&meta)?;
    program.extend(identity(&env));
    let codex_home = Path::new(&env["CODEX_HOME"]);
    // O 1M de contexto é padrão do Hangar, não do Codex: a bancada limpa fica com o do harness.
    let clean = bench_clean(&meta);
    let mut overrides = if clean { clean_overrides(codex_home,&base.home) } else { session_overrides(codex_home,&config) };
    if bench_memory_off(&meta) { overrides.extend(MEMORY_OFF.map(str::to_owned)); }
    program.extend(overrides.into_iter().flat_map(|value|["-c".to_owned(),value]));
    if !clean { program.extend(catalog_overrides(codex_home)); }
    Ok(Launch { program,env })
}

/// Sessão da bancada no ambiente limpo (`bench_env: "clean"` no sidecar).
pub fn bench_clean(meta:&Value) -> bool { crate::session_open::BenchEnv::of_meta(meta) == Some(crate::session_open::BenchEnv::Clean) }

/// Sessão da bancada sem memória de conversas antigas (`clean` ou `user_no_memory`).
fn bench_memory_off(meta:&Value) -> bool { crate::session_open::BenchEnv::of_meta(meta).is_some_and(crate::session_open::BenchEnv::memory_off) }

/// Os hooks de lembrança da memória do Hangar: fora de toda sessão da bancada, que a memória recusa.
fn hangar_memory_hooks(meta:&Value) -> bool { crate::session_open::BenchEnv::of_meta(meta).is_none() }

/// As `-c` que desligam a memória do Codex.
const MEMORY_OFF:[&str;2] = ["features.memories=false","features.external_agent_memory_import=false"];

/// A sessão Codex sem terminal sobe (ou volta a subir) no app-server compartilhado da conta. A bancada limpa e a sem
/// memória nunca: as `-c` delas valem para o processo inteiro, e o pool a recusaria e deixaria sem processo. A isolada
/// também não: o envelope de leitura é do processo.
pub fn shared_pool(provider:&str,meta:&Value,pool_enabled:bool) -> bool {
    provider == "codex" && pool_enabled && !bench_memory_off(meta) && meta.get("bench_isolation").is_none_or(Value::is_null)
}

/// O `-c` do Codex separa o caminho por ponto: MCP ou catálogo com nome fora disso não tem como ser mudado por ele.
fn dotted_key(id:&str) -> bool { id.bytes().all(|b|b.is_ascii_alphanumeric() || b == b'_' || b == b'-') }

/// Os nomes dos `[mcp_servers.*]` do `config.toml` da conta; arquivo ausente ou ilegível = nenhum.
fn user_mcp_ids(codex_home:&Path) -> Vec<String> {
    read_config(codex_home)
        .and_then(|config|config.get("mcp_servers").and_then(toml::Value::as_table).map(|servers|servers.keys().cloned().collect()))
        .unwrap_or_default()
}

/// O que fica ligado na bancada limpa do Codex e o que sai além do pedido: o `app-server` não pula as instruções
/// globais do `CODEX_HOME` nem o resto do `config.toml`, e `features.hooks=false` derruba também os hooks do projeto.
pub fn clean_gaps(codex_home:&Path) -> (Vec<String>,Vec<&'static str>) {
    let present = |name:&str|std::fs::metadata(codex_home.join(name)).is_ok_and(|m|m.is_file() && m.len() > 0);
    let mut left_on = Vec::new();
    if present("AGENTS.override.md") || present("AGENTS.md") { left_on.push("codex_global_instructions".to_owned()); }
    if present("config.toml") { left_on.push("codex_user_config".to_owned()); }
    left_on.extend(user_mcp_ids(codex_home).into_iter().filter(|id|!dotted_key(id)).map(|id|format!("codex_mcp:{id}")));
    (left_on,vec!["codex_project_hooks"])
}

/// As `-c` da bancada limpa além das da memória (`MEMORY_OFF`), medidas no Codex do `app-server`: hooks, apps e
/// plugins desligados, sem instruções de desenvolvedor nem arquivo de projeto além do `AGENTS.md`, cada MCP do
/// `config.toml` desligado (o `-c mcp_servers={}` mescla e não apaga nada) e cada skill do usuário desligada pelo
/// caminho. As do `.system` vêm com o Codex e ficam.
pub(crate) fn clean_overrides(codex_home:&Path,home:&Path) -> Vec<String> {
    let mut overrides:Vec<String> = ["features.hooks=false",
        "features.apps=false","features.plugins=false","developer_instructions=\"\"","project_doc_fallback_filenames=[]"]
        .map(str::to_owned).into();
    for id in user_mcp_ids(codex_home) {
        if dotted_key(&id) {
            overrides.push(format!("mcp_servers.{id}.enabled=false"));
        } else {
            // Fica ligado e a abertura o lista em `env_left_on` (`clean_gaps`).
            tracing::warn!(server=%id,"bancada limpa: MCP do usuário com nome fora do formato ficou ligado");
        }
    }
    let mut skills = std::collections::BTreeSet::new();
    user_skills(&codex_home.join("skills"),&mut skills,0);
    user_skills(&home.join(".agents").join("skills"),&mut skills,0);
    if !skills.is_empty() {
        let items:Vec<String> = skills.iter().map(|path|format!("{{path={},enabled=false}}",toml_string(path))).collect();
        overrides.push(format!("skills.config=[{}]",items.join(",")));
    }
    overrides
}

/// Os `SKILL.md` de uma raiz de skills, com o caminho escrito e o real (o Codex compara pelo real, e a raiz do
/// usuário costuma ser feita de atalhos). Pasta escondida fica de fora, e com ela o `.system` do Codex.
fn user_skills(dir:&Path,found:&mut std::collections::BTreeSet<String>,depth:usize) {
    const MAX_DEPTH:usize = 6;
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with('.') { continue; }
        let path = entry.path();
        if !std::fs::metadata(&path).is_ok_and(|m|m.is_dir()) { continue; }
        let skill = path.join("SKILL.md");
        if skill.is_file() {
            found.insert(skill.to_string_lossy().into_owned());
            if let Ok(real) = std::fs::canonicalize(&skill) {
                found.insert(hangar_core::fs::without_verbatim(real).to_string_lossy().into_owned());
            }
        } else if depth + 1 < MAX_DEPTH {
            user_skills(&path,found,depth + 1);
        }
    }
}

fn merged_meta(sidecar_dir:&Path,meta:&Value) -> Value {
    let mut meta = meta.clone();
    let current = meta["name"].as_str().and_then(|name|codex_sidecar::load(&codex_sidecar::path(sidecar_dir,name)));
    if let (Some(current),Value::Object(fields)) = (current,&mut meta) && current.get("key").is_some_and(|key|Some(key) == fields.get("key")) {
        fields.extend(current);
    }
    meta
}

/// Overrides por thread passados em `thread/start` e `thread/resume` sem terminal: mantém a identidade
/// da sessão no shell de comandos, no MCP `hangar` e o limite de saída mesmo sobre um processo compartilhado.
pub fn thread_config(meta:&Value) -> Option<serde_json::Map<String,Value>> {
    let mut map = serde_json::Map::new();
    if let Some(name) = meta["name"].as_str().filter(|s|!s.is_empty()) {
        map.insert("shell_environment_policy.set.CP_SESSION_NAME".into(),json!(name));
    }
    if let Some(key) = meta["key"].as_str().filter(|s|!s.is_empty()) {
        map.insert("shell_environment_policy.set.CP_SESSION_KEY".into(),json!(key));
        map.insert("shell_environment_policy.set.HANGAR_CANO_KEY".into(),json!(key));
        // Nenhuma sessão da bancada leva os hooks da memória do Hangar, que as recusa; a limpa nem o MCP `hangar`.
        let clean = bench_clean(meta);
        if hangar_memory_hooks(meta) { map.extend(recall::flags(key).into_iter().map(|(name,value)|(name,json!(value)))); }
        // O `env_http_headers` lê o ambiente do app-server, e o do pool não tem a chave de nenhuma sessão.
        if !clean && meta["codex_home"].as_str().is_some_and(|home|hangar_mcp_registered(Path::new(home))) {
            map.insert("mcp_servers.hangar.http_headers.X-Hangar-Key".into(),json!(key));
        }
    }
    if let Some(limit) = meta["tool_output_token_limit"].as_u64().filter(|limit|*limit > 0) {
        map.insert("tool_output_token_limit".into(),json!(limit));
    }
    (!map.is_empty()).then_some(map)
}

/// O Codex recusa o `thread/start` com `http_headers` num MCP ausente (`invalid transport`) ou stdio.
fn hangar_mcp_registered(codex_home:&Path) -> bool {
    std::fs::read_to_string(codex_home.join("config.toml"))
        .is_ok_and(|raw|hangar_registration::mcp_register::codex_hangar_server(&raw).is_some_and(|server|server.contains_key("url")))
}

/// Comando, ambiente e chave de agrupamento do `codex app-server` compartilhado por conta: exclui
/// configurações por sessão (passadas em `thread/start` e `thread/resume`) e descarrega threads ao
/// encerrar a assinatura (`thread_unload_delay_secs=0`).
pub fn pool_launch_env(base:&AccountEnvironment,sidecar_dir:&Path,meta:&Value) -> Result<(super::codex_pool::PoolKey,Launch),RuntimeError> {
    let meta = merged_meta(sidecar_dir,meta);
    // Valida modo e limite antes de adquirir o pool para nunca aceitar sidecar estragado.
    let _ = argv(&meta)?;
    // As `-c` da bancada limpa e da sem memória não passam pelo pool: subir nele abriria a sessão com o ambiente do usuário.
    if bench_memory_off(&meta) { return Err(refused("launch_bench_clean_pool","a sessão limpa ou sem memória da bancada não usa o app-server compartilhado")); }
    let config = runtime_config(base);
    let id = match &meta["codex_account"] {
        Value::Null=>"default",
        Value::String(id) if id.is_empty()=>"default",
        Value::String(id)=>id.as_str(),
        _=>return Err(refused("codex_account_invalid_name","conta Codex do sidecar não é texto")),
    };
    let account = AccountService::new(base.clone()).resolve(Provider::Codex,id)
        .map_err(|error|refused(error.code,&format!("conta Codex indisponível: {}",error.code)))?;
    let mut env = base.codex(&account);
    // Servidor subido de dentro de uma sessão daria a identidade dela a todas as do pool pelo `env_http_headers`.
    for var in ["TMUX","TMUX_PANE","CP_SESSION_NAME","CP_SESSION_KEY"] { env.remove(var); }
    env.insert("HANGAR_CANO_OWNER".into(),base.home.to_string_lossy().into_owned());
    for var in STALE_AUX_VARS.iter().chain(&PER_BOOT_VARS) { env.remove(*var); }
    let proxy = hangar_jev_aux_usage::ProxyAccess::from_env(|key|base.base.get(key).cloned());
    env.extend(jev_env(meta["jev"].as_bool() == Some(true),&config,proxy.as_ref()));

    let account_home = std::path::PathBuf::from(
        env.get("CODEX_HOME")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| refused("codex_account_invalid", "CODEX_HOME ausente no ambiente da conta"))?,
    );
    let mut extra_args = vec!["-c".to_owned(),"thread_unload_delay_secs=0".to_owned()];
    extra_args.extend(session_overrides(&account_home,&config).into_iter().flat_map(|value|["-c".to_owned(),value]));
    let mut program = vec!["codex".to_owned(),"app-server".to_owned(),"--stdio".to_owned()];
    program.extend(extra_args.clone());
    program.extend(catalog_overrides(&account_home));

    let codex_bin = super::process::resolve_program("codex",env.iter())
        .unwrap_or_else(||std::path::PathBuf::from("codex"));
    let pool_key = super::codex_pool::PoolKey {
        account_home,
        codex_bin,
        extra_args,
        env_fingerprint:super::codex_pool::env_fingerprint(&env),
    };
    env.insert("HANGAR_CANO_KEY".into(),pool_key.cano_key());
    Ok((pool_key,Launch { program,env }))
}

/// As `-c` que o Hangar põe em toda sessão Codex do usuário: o contexto de 1M e a sugestão de plugins desligada.
pub fn session_overrides(codex_home:&Path,runtime_config:&Value) -> Vec<String> {
    let mut overrides = context_overrides(codex_home,runtime_config);
    overrides.extend(suggest_override(codex_home));
    overrides
}

/// O catálogo que vem com o Codex Desktop.
const BUNDLED_CATALOG:&str = "openai-bundled";

/// Ao subir, o app-server baixa de novo os catálogos Git: o grande estoura o prazo e avisa na conversa, e o plugin que
/// mudou perde a aprovação dos hooks. Como `local`, ele lê a cópia que a manutenção do Hangar já atualiza ao fundo.
/// O embutido no Desktop vai com a pasta da própria conta. Só na conta preparada, a que a manutenção cobre, e só com a cópia no lugar: sem ela, o catálogo sumiria da lista.
/// Fora do comando do pane e da chave do pool: o psmux perde as aspas, e um catálogo novo não troca o app-server aberto.
pub fn catalog_overrides(codex_home:&Path) -> Vec<String> {
    if !codex_home.join(PREPARED_MARKER).is_file() { return Vec::new(); }
    let config = read_config(codex_home).unwrap_or_default();
    config.get("marketplaces").and_then(toml::Value::as_table).into_iter().flatten()
        .filter_map(|(name,market)| {
            let field = |key:&str|market.get(key).and_then(toml::Value::as_str);
            let bundled = codex_home.join(".tmp").join("bundled-marketplaces").join(name);
            match field("source_type") {
                Some("git") if !name.is_empty() && dotted_key(name)=>Some((name,codex_home.join(".tmp").join("marketplaces").join(name))),
                // Na conta por atalho o `config.toml` traz a pasta da padrão, e o Codex só aceita este catálogo na da própria conta.
                Some("local") if name == BUNDLED_CATALOG && field("source") != Some(&*bundled.to_string_lossy())=>Some((name,bundled)),
                _=>None,
            }
        })
        .filter(|(_,copy)|[".agents/plugins/marketplace.json",".claude-plugin/marketplace.json"].iter().any(|manifest|copy.join(manifest).is_file()))
        .flat_map(|(name,copy)|[format!("marketplaces.{name}.source_type=\"local\""),
            format!("marketplaces.{name}.source={}",toml_string(&copy.to_string_lossy()))])
        .flat_map(|value|["-c".to_owned(),value]).collect()
}

/// Para oferecer plugin que a conta não tem, o Codex relê o catálogo remoto inteiro antes de cada pedido ao modelo.
/// A escolha escrita no `config.toml` da conta (ou no perfil ativo) manda.
fn suggest_override(codex_home:&Path) -> Option<String> {
    let config = read_config(codex_home)?;
    // A tabela `[tool_suggest]` ajusta a sugestão: quem a escreveu conta com ela ligada.
    let chosen = |table:&toml::Table|table.contains_key("tool_suggest") || table.get("features").and_then(|features|features.get("tool_suggest")).is_some();
    (!chosen(&config) && !active_profile(&config).is_some_and(chosen)).then(||"features.tool_suggest=false".to_owned())
}

/// O `config.toml` da conta; ausente é vazio, e ilegível ou inválido é `None`: o próprio Codex o recusa.
fn read_config(codex_home:&Path) -> Option<toml::Table> {
    match std::fs::read_to_string(codex_home.join("config.toml")) {
        Ok(raw)=>toml::from_str(&raw).ok(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound=>Some(toml::Table::new()),
        Err(_)=>None,
    }
}

fn active_profile(config:&toml::Table) -> Option<&toml::Table> {
    let name = config.get("profile").and_then(toml::Value::as_str)?;
    config.get("profiles")?.get(name)?.as_table()
}

/// Contexto de 1M e compactação de 900 mil, os valores que `codex_opcoes.py` grava ao ligar.
const CONTEXT:u64 = 1_000_000;
const COMPACTION:u64 = 900_000;

/// O 1M é o padrão do Hangar: sem `model_context_window` no `config.toml` da conta (nem no perfil
/// ativo), a sessão sobe com ele, a menos que a pessoa o tenha desligado (`codex_extended_context`).
/// O Codex limita ao teto de cada modelo. Arquivo ilegível fica com o Codex, que o recusa sozinho.
pub fn context_overrides(codex_home:&Path,runtime_config:&Value) -> Vec<String> {
    if runtime_config["codex_extended_context"] == Value::Bool(false) { return Vec::new(); }
    let Some(config) = read_config(codex_home) else { return Vec::new() };
    let profile = active_profile(&config);
    let set = |key:&str|config.contains_key(key) || profile.is_some_and(|p|p.contains_key(key));
    if set("model_context_window") { return Vec::new(); }
    let mut overrides = vec![format!("model_context_window={CONTEXT}")];
    if !set("model_auto_compact_token_limit") { overrides.push(format!("model_auto_compact_token_limit={COMPACTION}")); }
    overrides
}

/// `identity_override`: a identidade da sessão no shell dos comandos do Codex, por `set` (vale com
/// qualquer `inherit` e soma ao `set` do usuário). Só as variáveis presentes no ambiente da subida.
pub fn identity(env:&BTreeMap<String,String>) -> Vec<String> {
    ["CP_SESSION_NAME","CP_SESSION_KEY","HANGAR_CANO_KEY","TMUX","TMUX_PANE"].into_iter()
        .filter_map(|name|env.get(name).filter(|v|!v.is_empty()).map(|value|(name,value)))
        .flat_map(|(name,value)|["-c".to_owned(),format!("shell_environment_policy.set.{name}={}",toml_string(value))]).collect()
}

/// String básica de TOML só em ASCII, como o `json.dumps` do Python a escrevia (`\uXXXX` no BMP), mas
/// válida também fora dele: o par de surrogates do JSON não é TOML, e o `-c` cairia no texto cru.
pub(crate) fn toml_string(value:&str) -> String {
    use std::fmt::Write;
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || (0x7f..=0xffff).contains(&(c as u32)) => { let _ = write!(out,"\\u{:04x}",c as u32); }
            c if (c as u32) > 0xffff => { let _ = write!(out,"\\U{:08x}",c as u32); }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(home:&Path) -> AccountEnvironment {
        let home = home.to_string_lossy();
        let map:BTreeMap<String,String> = [("HOME",&*home),("USERPROFILE",&*home),("PATH","/bin"),("TMUX","/tmp/tmux-1/default,1,0"),("TMUX_PANE","%3"),
            ("OPENAI_API_KEY","sk-main"),("HANGAR_INTERNAL_SECRET","s")].into_iter().map(|(k,v)|(k.into(),v.into())).collect();
        AccountEnvironment::from_map(map)
    }

    /// O argv de hoje (`sem_terminal.argv`) para o mesmo sidecar.
    #[test]
    fn argv_matches_the_python_launcher_command() {
        let meta = json!({"permission_mode":"approve for me ","tool_output_token_limit":9,"service_tier":"fast"});
        assert_eq!(argv(&meta).unwrap(),["codex","app-server","--stdio","-c","sandbox_mode=\"workspace-write\"","-c","approval_policy=\"on-request\"",
            "-c","tool_output_token_limit=9","-c","service_tier=\"fast\""]);
        // Sem modo: o padrão que a abertura gravou.
        for meta in [json!({}),json!({"permission_mode":null,"service_tier":null})] {
            assert_eq!(argv(&meta).unwrap(),["codex","app-server","--stdio","-c","sandbox_mode=\"danger-full-access\"","-c","approval_policy=\"never\""]);
        }
        for bad in [json!({"tool_output_token_limit":0}),json!({"tool_output_token_limit":-1}),json!({"tool_output_token_limit":1.5}),
            json!({"tool_output_token_limit":true}),json!({"permission_mode":3})] {
            assert!(argv(&bad).is_err(),"{bad}");
        }
    }

    /// A identidade da sessão vai ao shell dos comandos do Codex (`identity_override` do Python);
    /// sem ela, com `inherit` diferente de `all`, o `hangar-send` de dentro assinava `cli`.
    #[test]
    fn launch_carries_the_session_identity_to_the_command_shell() {
        let home = tempfile::tempdir().unwrap();
        let sidecars = home.path().join("sidecars");
        let launch = launch_env(&base(home.path()),&sidecars,&json!({"name":"cx \"a\"","key":"k1","permission_mode":"Full Access"})).unwrap();
        let tail:Vec<&str> = launch.program.iter().map(String::as_str).skip(7).take(6).collect();
        assert_eq!(tail,["-c","shell_environment_policy.set.CP_SESSION_NAME=\"cx \\\"a\\\"\"","-c","shell_environment_policy.set.CP_SESSION_KEY=\"k1\"",
            "-c","shell_environment_policy.set.HANGAR_CANO_KEY=\"k1\""],"TMUX e TMUX_PANE saem do ambiente do cano: nada a repassar");
    }

    /// A identidade vai como string TOML só em ASCII: ç como `ç` (o argv do lançador Python), emoji
    /// como `\U0001f600` (o par de surrogates do JSON não é TOML). Vale para o sem terminal e o com terminal.
    #[test]
    fn the_identity_is_a_valid_ascii_toml_string_for_any_name() {
        let name = "Sessão ç 😀 \"x\"\\\t\u{7f}";
        let quoted = toml_string(name);
        assert_eq!(quoted, "\"Sess\\u00e3o \\u00e7 \\U0001f600 \\\"x\\\"\\\\\\t\\u007f\"");
        assert!(quoted.is_ascii());
        let parsed:toml::Table = toml::from_str(&format!("v = {quoted}")).unwrap();
        assert_eq!(parsed["v"].as_str(),Some(name),"o Codex lê o nome de volta");
        let home = tempfile::tempdir().unwrap();
        let launch = launch_env(&base(home.path()),&home.path().join("sidecars"),&json!({"name":name,"key":"k1"})).unwrap();
        assert!(launch.program.contains(&format!("shell_environment_policy.set.CP_SESSION_NAME={quoted}")),"sem terminal: {:?}",launch.program);
        let env:BTreeMap<String,String> = [("CP_SESSION_NAME".to_owned(),name.to_owned())].into_iter().collect();
        assert_eq!(identity(&env),["-c".to_owned(),format!("shell_environment_policy.set.CP_SESSION_NAME={quoted}")],"com terminal (o lançador usa esta mesma)");
    }

    /// Sem nada salvo, 1M; o desligado gravado no Hangar e o valor escrito no `config.toml` mandam.
    #[test]
    fn context_defaults_to_one_million_when_nothing_is_saved() {
        let home = tempfile::tempdir().unwrap();
        let one_million = ["model_context_window=1000000","model_auto_compact_token_limit=900000"];
        assert_eq!(context_overrides(home.path(),&json!({})),one_million,"instalação nova, sem config.toml");
        std::fs::write(home.path().join("config.toml"),"model = \"gpt-6.1-sol\"\n").unwrap();
        assert_eq!(context_overrides(home.path(),&json!({"codex_extended_context":true})),one_million);
        assert!(context_overrides(home.path(),&json!({"codex_extended_context":false})).is_empty(),"desligado pela pessoa");
        std::fs::write(home.path().join("config.toml"),"model_auto_compact_token_limit = 250000\n").unwrap();
        assert_eq!(context_overrides(home.path(),&json!({})),one_million[..1],"compactação própria continua valendo");
        for explicit in ["model_context_window = 300000\n","model_context_window = 1000000\n",
            "profile = \"p\"\n[profiles.p]\nmodel_context_window = 300000\n"] {
            std::fs::write(home.path().join("config.toml"),explicit).unwrap();
            assert!(context_overrides(home.path(),&json!({})).is_empty(),"{explicit}");
        }
        std::fs::write(home.path().join("config.toml"),"não é toml [").unwrap();
        assert!(context_overrides(home.path(),&json!({})).is_empty(),"o próprio Codex recusa o arquivo");
    }

    /// Desligada por padrão; quem escreveu a escolha no `config.toml` fica com ela, ligada ou não.
    #[test]
    fn plugin_suggestions_stay_off_unless_the_account_chose() {
        let home = tempfile::tempdir().unwrap();
        let off = Some("features.tool_suggest=false".to_owned());
        assert_eq!(suggest_override(home.path()),off,"instalação nova, sem config.toml");
        for (config,expected) in [("[features]\nhooks = true\n",off),("[features]\ntool_suggest = true\n",None),
            ("[tool_suggest]\ndisabled_tools = []\n",None),
            ("profile = \"p\"\n[profiles.p.features]\ntool_suggest = true\n",None),("não é toml [",None)] {
            std::fs::write(home.path().join("config.toml"),config).unwrap();
            assert_eq!(suggest_override(home.path()),expected,"{config}");
        }
    }

    #[test]
    fn every_headless_launch_turns_plugin_suggestions_off() {
        let home = tempfile::tempdir().unwrap();
        let (base,dir,meta) = (base(home.path()),home.path().join("sidecars"),json!({"name":"cx","key":"k1"}));
        for launch in [launch_env(&base,&dir,&meta).unwrap(),pool_launch_env(&base,&dir,&meta).unwrap().1] {
            assert!(launch.program.windows(2).any(|w|w == ["-c","features.tool_suggest=false"]),"{:?}",launch.program);
        }
    }

    /// Só o catálogo Git com cópia baixada vira `local`, com as duas chaves, na conta que a manutenção cobre.
    #[test]
    fn downloaded_git_catalogs_are_read_from_their_copy() {
        let home = tempfile::tempdir().unwrap();
        let codex_home = home.path().join(".codex");
        let copies = codex_home.join(".tmp").join("marketplaces");
        std::fs::create_dir_all(copies.join("empty")).unwrap();
        for name in ["big","here","a.b"] {
            std::fs::create_dir_all(copies.join(name).join(".claude-plugin")).unwrap();
            std::fs::write(copies.join(name).join(".claude-plugin/marketplace.json"),"{}").unwrap();
        }
        std::fs::write(codex_home.join("config.toml"),"[marketplaces.big]\nsource_type = \"git\"\nsource = \"https://example.invalid/big\"\n\
            [marketplaces.here]\nsource_type = \"local\"\n[marketplaces.empty]\nsource_type = \"git\"\n[marketplaces.\"a.b\"]\nsource_type = \"git\"\n").unwrap();
        assert!(catalog_overrides(&codex_home).is_empty(),"sem a manutenção, o Codex segue atualizando sozinho");
        std::fs::write(codex_home.join(PREPARED_MARKER),"").unwrap();
        let expected = ["-c".to_owned(),"marketplaces.big.source_type=\"local\"".to_owned(),
            "-c".to_owned(),format!("marketplaces.big.source={}",toml_string(&copies.join("big").to_string_lossy()))];
        assert_eq!(catalog_overrides(&codex_home),expected);
        assert!(!session_overrides(&codex_home,&json!({})).iter().any(|value|value.starts_with("marketplaces.")),"fora do comando do pane");

        let (base,dir,meta) = (base(home.path()),home.path().join("sidecars"),json!({"name":"cx","key":"k1"}));
        let (pool,launch) = pool_launch_env(&base,&dir,&meta).unwrap();
        assert!(!pool.extra_args.iter().any(|value|value.starts_with("marketplaces.")),"fora da chave do app-server compartilhado");
        let expected = catalog_overrides(&pool.account_home);
        assert_eq!(expected.len(),4);
        for program in [launch.program,launch_env(&base,&dir,&meta).unwrap().program] { assert!(program.ends_with(&expected),"{program:?}"); }
    }

    /// O Codex só aceita o catálogo embutido na pasta da própria conta, e o `config.toml` por atalho traz a da padrão.
    #[test]
    fn bundled_catalog_points_to_the_account_itself() {
        let home = tempfile::tempdir().unwrap();
        let (default,account) = (home.path().join(".codex"),home.path().join(".codex-work"));
        let bundled = |home:&Path|home.join(".tmp").join("bundled-marketplaces").join("openai-bundled");
        let config = format!("[marketplaces.openai-bundled]\nsource_type = \"local\"\nsource = {}\n",toml_string(&bundled(&default).to_string_lossy()));
        for codex_home in [&default,&account] {
            std::fs::create_dir_all(bundled(codex_home).join(".agents/plugins")).unwrap();
            std::fs::write(bundled(codex_home).join(".agents/plugins/marketplace.json"),"{}").unwrap();
            std::fs::write(codex_home.join("config.toml"),&config).unwrap();
            std::fs::write(codex_home.join(PREPARED_MARKER),"").unwrap();
        }
        assert!(catalog_overrides(&default).is_empty());
        assert_eq!(catalog_overrides(&account),["-c".to_owned(),"marketplaces.openai-bundled.source_type=\"local\"".to_owned(),
            "-c".to_owned(),format!("marketplaces.openai-bundled.source={}",toml_string(&bundled(&account).to_string_lossy()))]);
    }

    #[test]
    fn headless_launch_opens_with_one_million_by_default() {
        let home = tempfile::tempdir().unwrap();
        let launch = launch_env(&base(home.path()),&home.path().join("sidecars"),&json!({"name":"cx","key":"k1"})).unwrap();
        assert!(launch.program.windows(2).any(|w|w == ["-c","model_context_window=1000000"]),"{:?}",launch.program);
    }

    #[test]
    fn unknown_stored_mode_refuses_instead_of_full_access() {
        for mode in ["turbo",""," ","Full","full-access","danger-full-access"] {
            let refused = argv(&json!({"permission_mode":mode})).unwrap_err();
            assert_eq!(refused.code,"launch_permission_mode","{mode:?}");
        }
        for (mode,sandbox,approval) in [("Ask for approval","read-only","on-request"),(" APPROVE FOR ME","workspace-write","on-request"),
            ("full access","danger-full-access","never")] {
            assert_eq!(argv(&json!({"permission_mode":mode})).unwrap()[3..7],
                ["-c".to_owned(),format!("sandbox_mode=\"{sandbox}\""),"-c".to_owned(),format!("approval_policy=\"{approval}\"")],"{mode:?}");
        }
    }

    #[test]
    fn jev_follows_the_session_choice_and_the_config_rule() {
        let proxy = hangar_jev_aux_usage::ProxyAccess::new(8765,"token-do-servidor").unwrap();
        let jev_env = |on:bool,config:&Value|jev_env(on,config,Some(&proxy));
        assert_eq!(jev_env(false,&json!({"jev_api_key":"k"})),BTreeMap::from([("HANGAR_JEV".into(),"off".into())]),"desligado: só o marcador");
        let on = jev_env(true,&json!({"jev_api_key":" sk-or-x ","jev_model":"typesafe/jev-latest","jev_texto_cmd":"c","jev_texto_modelo":" "}));
        assert_eq!(on,BTreeMap::from([("HANGAR_JEV".into(),"on".into()),("TYPESAFE_API_KEY".into(),"sk-or-x".into()),
            ("JEV_ENDPOINT".into(),"https://openrouter.ai/api/alpha/decisions".into()),("JEV_MODEL".into(),"~typesafe/jev-latest".into()),
            ("JEV_AUX_MODE".into(),"session".into()),("JEV_TEXTO_CMD".into(),"c".into())]),"sem auxiliar gravado, a ajuda é a sessão");
        let typesafe = jev_env(true,&json!({"jev_api_key":"k"}));
        assert_eq!((typesafe["JEV_ENDPOINT"].as_str(),typesafe["JEV_MODEL"].as_str()),("https://api.typesafe.ai/v1/systemone","jev-latest"));
        assert_eq!(jev_env(true,&json!({})),BTreeMap::from([("HANGAR_JEV".into(),"on".into()),("JEV_AUX_MODE".into(),"session".into())]),"sem chave não inventa destino");
        let api = jev_env(true,&json!({"jev_aux_mode":"api","jev_texto_base_url":"https://h/v1","jev_texto_api_key":"k"}));
        assert_eq!((api.get("JEV_AUX_MODE"),api.get("JEV_AUX_API_KEY"),api.get("JEV_TEXTO_API_KEY")),(None,Some(&proxy.token),None),
            "api: o auxiliar chega pelo proxy, sem o marcador e sem a chave do provedor");
        assert_eq!(api.get("JEV_AUX_BASE_URL"),Some(&proxy.base_url));
        let saved = jev_env(true,&json!({"jev_texto_base_url":"https://h/v1","jev_texto_api_key":"k"}));
        assert_eq!((saved.get("JEV_AUX_MODE"),saved.get("JEV_AUX_API_KEY")),(None,Some(&proxy.token)),"sem escolha, o auxiliar gravado vem primeiro");
        let unreachable = super::jev_env(true,&json!({"jev_aux_mode":"api","jev_texto_base_url":"https://h/v1","jev_texto_api_key":"k"}),None);
        assert_eq!((unreachable.get("JEV_AUX_MODE").map(String::as_str),unreachable.get("JEV_TEXTO_API_KEY")),(Some("session"),None),"sem o proxy a chave não vai: a dúvida volta");
        let cleared = jev_env(true,&json!({"jev_aux_base_url":"","jev_texto_base_url":"https://h/v1"}));
        assert_eq!(cleared.get("JEV_AUX_MODE").map(String::as_str),Some("session"),"endereço do auxiliar apagado vence o de antes da migração, como na leitura");
        assert_eq!(jev_env(true,&json!({"jev_aux_api_key":"k"})).get("JEV_AUX_MODE"),None,"só a chave gravada também é auxiliar");
        let session = jev_env(true,&json!({"jev_aux_mode":"session","jev_texto_base_url":"https://h/v1","jev_texto_api_key":"k","jev_texto_cmd":"c"}));
        assert_eq!(session,BTreeMap::from([("HANGAR_JEV".into(),"on".into()),("JEV_AUX_MODE".into(),"session".into()),("JEV_TEXTO_CMD".into(),"c".into())]),
            "ajuda pela sessão: o marcador, sem o auxiliar antigo");
    }

    /// O ambiente de hoje (`sem_terminal._ambiente`) para a conta padrão e para uma adicional.
    #[test]
    fn environment_matches_the_python_session_environment() {
        let home = tempfile::tempdir().unwrap();
        let claude = home.path().join(".claude");
        std::fs::create_dir_all(&claude).unwrap();
        std::fs::write(claude.join("runtime-config.json"),json!({"jev_api_key":"k"}).to_string()).unwrap();
        let base = base(home.path());
        let meta = json!({"name":"cx","key":"k1","jev":true});
        let env = environment(&base,&meta,&runtime_config(&base)).unwrap();
        assert_eq!(env["CODEX_HOME"],home.path().join(".codex").to_string_lossy(),"padrão: CODEX_HOME do servidor ou ~/.codex");
        assert_eq!((env["CP_SESSION_NAME"].as_str(),env["CP_SESSION_KEY"].as_str(),env["HANGAR_CANO_KEY"].as_str()),("cx","k1","k1"));
        assert_eq!(env["HANGAR_CANO_OWNER"],home.path().to_string_lossy());
        assert_eq!((env["HANGAR_JEV"].as_str(),env["TYPESAFE_API_KEY"].as_str()),("on","k"));
        assert_eq!(env["OPENAI_API_KEY"],"sk-main","a padrão herda a identidade do servidor");
        assert!(!env.contains_key("TMUX") && !env.contains_key("TMUX_PANE"),"o pane do operador não vai junto");
        assert!(!env.contains_key("HANGAR_INTERNAL_SECRET"));
        let mut map:BTreeMap<String,String> = [("HOME",home.path().to_string_lossy().into_owned()),("JEV_TEXTO_API_KEY","herdada".into()),("JEV_AUX_API_KEY","herdada".into()),
            ("JEV_TEXTO_CMD","c".into())].into_iter().map(|(k,v)|(k.into(),v)).collect();
        map.insert("PATH".into(),"/bin".into());
        let inherited = AccountEnvironment::from_map(map);
        let env = environment(&inherited,&meta,&json!({"jev_aux_mode":"session"})).unwrap();
        assert!(!env.contains_key("JEV_TEXTO_API_KEY") && !env.contains_key("JEV_AUX_API_KEY"),"ajuda pela sessão: a chave herdada do servidor não vai ao Codex");
        assert_eq!(env["JEV_TEXTO_CMD"],"c");
        // Adicional: sem a identidade da principal; apagada ou sem marcador falha com o código da conta.
        let other = home.path().join(".codex-work");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join(crate::accounts::storage::CODEX_MARKER),json!({"version":1,"id":"work"}).to_string()).unwrap();
        let env = environment(&base,&json!({"name":"cx","key":"k1","codex_account":"work"}),&json!({})).unwrap();
        assert_eq!(env["CODEX_HOME"],crate::accounts::catalog::resolved(&other).to_string_lossy());
        assert!(!env.contains_key("OPENAI_API_KEY"));
        assert_eq!(env["HANGAR_JEV"],"off");
        assert_eq!(environment(&base,&json!({"name":"cx","key":"k1","codex_account":"gone"}),&json!({})).unwrap_err().code,"codex_account_not_found");
        assert_eq!(environment(&base,&json!({"name":"cx"}),&json!({})).unwrap_err().code,"launch_meta");
    }

    #[test]
    fn the_sidecar_of_the_same_key_wins_over_the_open_meta() {
        let home = tempfile::tempdir().unwrap();
        let dir = codex_sidecar::dir(home.path());
        std::fs::create_dir_all(&dir).unwrap();
        let base = base(home.path());
        let meta = json!({"name":"cx","key":"k1","permission_mode":"Full Access"});
        std::fs::write(codex_sidecar::path(&dir,"cx"),json!({"name":"cx","key":"k1","permission_mode":"Ask for approval"}).to_string()).unwrap();
        assert!(launch_env(&base,&dir,&meta).unwrap().program.contains(&"sandbox_mode=\"read-only\"".to_owned()),"modo trocado depois de abrir");
        std::fs::write(codex_sidecar::path(&dir,"cx"),json!({"name":"cx","key":"k2","permission_mode":"Ask for approval"}).to_string()).unwrap();
        assert!(launch_env(&base,&dir,&meta).unwrap().program.contains(&"sandbox_mode=\"danger-full-access\"".to_owned()),"outra vida não conta");
    }

    #[test]
    fn pool_launch_shares_key_across_sessions_of_same_account_and_isolates_jev_and_accounts() {
        let home = tempfile::tempdir().unwrap();
        let dir = codex_sidecar::dir(home.path());
        std::fs::create_dir_all(&dir).unwrap();
        let other = home.path().join(".codex-work");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join(crate::accounts::storage::CODEX_MARKER),json!({"version":1,"id":"work"}).to_string()).unwrap();
        let mut map = base(home.path()).base;
        map.extend([("CP_SESSION_NAME".to_owned(),"servidor".to_owned()),("CP_SESSION_KEY".to_owned(),"k-servidor".to_owned())]);
        let base = AccountEnvironment::from_map(map);

        let (key_a, launch_a) = pool_launch_env(&base,&dir,&json!({"name":"s1","key":"k1","permission_mode":"Full Access","tool_output_token_limit":4096})).unwrap();
        let (key_b, launch_b) = pool_launch_env(&base,&dir,&json!({"name":"s2","key":"k2","permission_mode":"Ask for approval"})).unwrap();
        assert_eq!(key_a, key_b, "duas sessões da mesma conta e mesmo Jev compartilham PoolKey");
        assert!(launch_a.program.windows(2).any(|w| w == ["-c","thread_unload_delay_secs=0"]), "{:?}", launch_a.program);
        assert!(!launch_a.program.iter().any(|a| a.contains("sandbox_mode") || a.contains("CP_SESSION_NAME")), "configs de sessão vão no thread/start, não no argv do pool");
        assert_eq!(launch_a.env.get("HANGAR_CANO_KEY").map(String::as_str), Some(key_a.cano_key().as_str()));
        assert!(!launch_a.env.contains_key("CP_SESSION_NAME") && !launch_a.env.contains_key("CP_SESSION_KEY"));
        assert_eq!(launch_a.env, launch_b.env);

        let (key_jev, _) = pool_launch_env(&base,&dir,&json!({"name":"s3","key":"k3","jev":true})).unwrap();
        assert_ne!(key_a, key_jev, "Jev ligado isola em outro PoolKey");

        let (key_work, _) = pool_launch_env(&base,&dir,&json!({"name":"s4","key":"k4","codex_account":"work"})).unwrap();
        assert_ne!(key_a, key_work, "outra conta isola em outro PoolKey");

        let err = pool_launch_env(&base,&dir,&json!({"name":"bad","key":"kb","permission_mode":"unknown"})).unwrap_err();
        assert_eq!(err.code, "launch_permission_mode");
    }

    #[test]
    fn pool_key_survives_a_server_restart() {
        let home = tempfile::tempdir().unwrap();
        let dir = codex_sidecar::dir(home.path());
        std::fs::create_dir_all(&dir).unwrap();
        let boot = |launcher:&str,invocation:&str| {
            let mut map = base(home.path()).base;
            for (key,value) in [("HANGAR_LAUNCHER_PID",launcher),("INVOCATION_ID",invocation),("JOURNAL_STREAM",invocation),
                ("NOTIFY_SOCKET","/run/systemd/notify"),("WATCHDOG_USEC","30000000"),("WATCHDOG_PID",launcher)] {
                map.insert(key.into(),value.into());
            }
            AccountEnvironment::from_map(map)
        };
        let meta = json!({"name":"s1","key":"k1"});
        let (before, _) = pool_launch_env(&boot("100","a1"),&dir,&meta).unwrap();
        let (after, launch) = pool_launch_env(&boot("200","b2"),&dir,&meta).unwrap();
        assert_eq!(before.cano_key(), after.cano_key(), "a subida seguinte adota o mesmo app-server");
        assert!(!launch.env.contains_key("HANGAR_LAUNCHER_PID") && !launch.env.contains_key("NOTIFY_SOCKET"));
    }

    /// A subida de novo de uma sessão Codex limpa (queda do app-server dela, troca de modo ou modelo) volta ao
    /// lançamento próprio, nunca ao pool da conta.
    #[test]
    fn the_clean_bench_relaunch_never_goes_to_the_shared_pool() {
        assert!(!shared_pool("codex",&json!({"bench_env":"clean"}),true));
        assert!(shared_pool("codex",&json!({"bench_env":"user"}),true),"o ambiente do usuário segue no pool");
        assert!(!shared_pool("codex",&json!({"bench_env":"user_no_memory"}),true),"as -c da memória são do processo");
        assert!(shared_pool("codex",&json!({}),true));
        assert!(!shared_pool("codex",&json!({}),false),"pool desligado");
        assert!(!shared_pool("claude",&json!({}),true));
    }

    /// A memória do Hangar recusa toda sessão da bancada: nenhuma leva os hooks dela. A do Codex e o pool seguem
    /// pelo ambiente escolhido.
    #[test]
    fn no_bench_session_carries_the_hangar_memory_hooks() {
        assert!(hangar_memory_hooks(&json!({})));
        for bench in ["clean","user","user_no_memory"] {
            assert!(!hangar_memory_hooks(&json!({"bench_env":bench})),"{bench}");
        }
        assert!(!bench_memory_off(&json!({"bench_env":"user"})),"o `user` mantém a memória do Codex");
    }

    #[test]
    fn a_user_mcp_that_cannot_be_switched_off_is_said_left_on() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("config.toml"),"[mcp_servers.alpha]\ncommand = \"x\"\n\n[mcp_servers.\"com.ponto\"]\ncommand = \"y\"\n").unwrap();
        let overrides = clean_overrides(home.path(),home.path());
        assert!(overrides.contains(&"mcp_servers.alpha.enabled=false".to_owned()));
        assert!(!overrides.iter().any(|o|o.contains("com.ponto")),"{overrides:?}");
        let (left_on,removed) = clean_gaps(home.path());
        assert_eq!(left_on,["codex_user_config","codex_mcp:com.ponto"]);
        assert_eq!(removed,["codex_project_hooks"]);
    }

    #[test]
    fn thread_config_carries_session_identity_and_tool_output_limit() {
        let cfg = thread_config(&json!({"name":"cx","key":"k1","tool_output_token_limit":9000})).unwrap();
        assert_eq!(cfg["shell_environment_policy.set.CP_SESSION_NAME"], "cx");
        assert_eq!(cfg["shell_environment_policy.set.CP_SESSION_KEY"], "k1");
        assert_eq!(cfg["shell_environment_policy.set.HANGAR_CANO_KEY"], "k1");
        assert_eq!(cfg["tool_output_token_limit"], 9000);
        assert!(thread_config(&json!({})).is_none());
    }

    #[test]
    fn thread_config_sends_the_session_key_to_the_hangar_mcp_only_when_registered() {
        let home = tempfile::tempdir().unwrap();
        let meta = json!({"name":"cx","key":"k1","codex_home":home.path()});
        let header = "mcp_servers.hangar.http_headers.X-Hangar-Key";
        assert!(!thread_config(&meta).unwrap().contains_key(header), "sem o MCP registrado o override derrubaria o thread/start");
        std::fs::write(home.path().join("config.toml"),"[mcp_servers.hangar]\ncommand = \"hangar-mcp-stdio\"\n").unwrap();
        assert!(!thread_config(&meta).unwrap().contains_key(header), "MCP stdio não aceita http_headers");
        std::fs::write(home.path().join("config.toml"),hangar_registration::mcp_register::codex_block("http://127.0.0.1:8765/mcp/","tok")).unwrap();
        assert_eq!(thread_config(&meta).unwrap()[header], "k1");
    }
}
