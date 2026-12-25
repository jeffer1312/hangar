use crate::accounts::{AccountService, environment::AccountEnvironment};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, sync::LazyLock};
use hangar_cliproxy_setup::login::{note_accepted, note_rejected, rejected};
use super::store;
use hangar_core::pycompat::truthy;

static PREFIX: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\A[A-Za-z0-9][A-Za-z0-9_.-]{0,63}\z").unwrap());
static LEGACY: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\Ahangar-[0-9a-f]{24}\z").unwrap());

#[derive(Clone)]
pub struct Local { pub base_url: String, pub api_key: String }

pub fn local(env: &AccountEnvironment) -> Result<Option<Local>, String> {
    use hangar_cliproxy_setup::config::{self, ReadError};
    let path = config::path(&env.home);
    let config = match config::read(&env.home) {
        Ok(Some(config)) => config, Ok(None) => return Ok(None),
        Err(ReadError::Io(e)) => return Err(format!("{}: {e}", path.display())),
        Err(ReadError::InvalidYaml) => return Err(format!("{}: YAML inválido", path.display())),
    };
    let api_key = config.client_keys.into_iter().next().ok_or_else(|| format!("{}: sem api-keys", path.display()))?;
    let base_url = config.base_url.map_err(|_| format!("{}: port inválida", path.display()))?;
    Ok(Some(Local { base_url, api_key }))
}

pub fn is_local(env: &AccountEnvironment, base: &str) -> Result<bool, String> { Ok(serves(local(env)?.as_ref(), base)) }
pub fn serves(local: Option<&Local>, base: &str) -> bool { local.is_some_and(|l| store::normalize_base(base.trim()) == l.base_url) }

pub fn credentials(env: &AccountEnvironment) -> Result<Vec<(PathBuf, Value)>, String> { Ok(read_credentials(env)?.0) }

/// As credenciais legíveis e, de cada arquivo que ficou de fora, o nome dele e o motivo.
fn read_credentials(env: &AccountEnvironment) -> Result<(Vec<(PathBuf, Value)>, Vec<String>), String> {
    let error = || "CLIProxyAPI: não consegui ler as credenciais locais".to_string();
    // As contas ficam onde o `auth-dir` do config manda; config ilegível já aparece em `local` com a causa.
    use hangar_cliproxy_setup::config;
    let dir = config::accounts_dir(&env.home, config::read(&env.home).ok().flatten().as_ref());
    let mut paths: Vec<_> = match fs::read_dir(&dir) {
        Ok(entries) => entries.map(|e| e.map(|e| e.path())).collect::<Result<Vec<_>, _>>().map_err(|_| error())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), Vec::new())), Err(_) => return Err(error()),
    };
    paths.retain(|p| p.extension().is_some_and(|e| e == "json")); paths.sort();
    let (mut records, mut skipped) = (Vec::new(), Vec::new());
    for path in paths {
        let read = match fs::read(&path).map(|bytes| serde_json::from_slice::<Value>(&bytes)) {
            Err(_) => Err("não consegui ler o arquivo"),
            Ok(Err(_)) => Err("JSON inválido"),
            Ok(Ok(data)) if !data.is_object() => Err("arquivo de credencial inválido"),
            Ok(Ok(data)) => Ok(data),
        };
        let fault = match &read {
            _ if path.is_symlink() => Some("credencial por link não é permitida"),
            Err(reason) => Some(*reason),
            Ok(data) => data.get("disabled").is_some_and(|v| !v.is_boolean()).then_some("campo disabled inválido"),
        };
        if let Some(reason) = fault { skipped.push(format!("{}: {reason}", path.file_name().unwrap_or_default().to_string_lossy())); }
        // O arquivo que não se lê o proxy também não carrega: não há prefixo dele a disputar.
        let Ok(mut data) = read else { continue };
        // Fica desligada, e o prefixo dela segue contando: o proxy segue o link e pode atender por ele.
        if fault.is_some() { data["disabled"] = json!(true); }
        records.push((path, data));
    }
    if !skipped.is_empty() && hangar_core::warn_limit::allow(None, "cliproxy_credential_skipped") {
        tracing::warn!(code = "cliproxy_credential_skipped", count = skipped.len(), "CLIProxyAPI: credencial ilegível ficou de fora; as outras seguem");
    }
    Ok((records, skipped))
}

/// A conta que faltou pode ser justo a do arquivo que não se leu: a recusa diz os dois.
fn missing(message: String, skipped: &[String]) -> String {
    if skipped.is_empty() { message } else { format!("{message}; credencial que não consegui usar: {}", skipped.join("; ")) }
}

/// As contas que o proxy atende (com o índice da credencial) e, de cada conta que ficou de fora, o motivo.
#[derive(Default)]
struct Associated { entries: Vec<(Value, usize)>, problems: Vec<(String, String)> }

fn associated(accounts: &AccountService, records: &[(PathBuf, Value)]) -> Result<Associated, String> {
    let visible = accounts.visible_codex_accounts().map_err(|e| e.message)?.into_iter().map(|a| (a.id,a.home)).collect();
    Ok(entries(visible, records))
}

/// Conta ChatGPT conectada só no proxy, sem conta Codex no Hangar.
pub const PROXY_ONLY: &str = "cpa-";
/// Só a forma que `proxy_only_id` gera: uma conta Codex chamada `cpa-x` continua sendo Codex.
pub fn is_proxy_only(account: &str) -> bool {
    static ID: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\Acpa-(?:[a-z0-9]{1,12}-)?[0-9a-f]{12}\z").unwrap());
    ID.is_match(account)
}

/// Sai de dentro da credencial, não do nome do arquivo: refazer o login troca o arquivo e não a conta.
/// O começo do e-mail vai junto porque o id aparece cru no rótulo da sessão.
fn proxy_only_id(record: &Value) -> Option<String> {
    let id = record["account_id"].as_str().filter(|s| !s.is_empty())?;
    let email = record["email"].as_str().unwrap_or("");
    let digest = ring::digest::digest(&ring::digest::SHA256, format!("{id}\n{email}").as_bytes());
    let hash: String = digest.as_ref()[..6].iter().map(|b| format!("{b:02x}")).collect();
    let local: String = email.split('@').next().unwrap_or("").to_lowercase().chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).take(12).collect();
    Some(if local.is_empty() { format!("{PROXY_ONLY}{hash}") } else { format!("{PROXY_ONLY}{local}-{hash}") })
}

pub fn binding_id(record: &Value) -> Option<String> {
    if record["type"] != "codex" || record["disabled"] == true { return None; }
    let id = record["account_id"].as_str().filter(|id| !id.is_empty())?;
    let hash = ring::digest::digest(&ring::digest::SHA256, id.as_bytes());
    Some(hash.as_ref().iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(""))
}

fn binding_record<'a>(records: &'a [(PathBuf, Value)], binding: &str) -> Result<(usize, &'a PathBuf, &'a Value), String> {
    let mut matches = records.iter().enumerate().filter(|(_, (_, row))| binding_id(row).as_deref() == Some(binding));
    let Some((index, (path, record))) = matches.next() else { return Err("CLIProxyAPI: a conta vinculada não está conectada".into()) };
    if matches.next().is_some() { return Err("CLIProxyAPI: mais de uma credencial ativa para a conta vinculada".into()) }
    Ok((index, path, record))
}

pub fn quota_bindings(env: &AccountEnvironment) -> Result<Vec<(String, String)>, String> {
    if local(env)?.is_none() { return Ok(Vec::new()); }
    let records = credentials(env)?;
    let mut bindings = std::collections::BTreeMap::new();
    for (_, row) in &records {
        if let Some(binding) = binding_id(row) {
            bindings.entry(binding).and_modify(|label| *label = None).or_insert_with(|| Some(row["email"].as_str().unwrap_or("ChatGPT").to_owned()));
        }
    }
    Ok(bindings.into_iter().filter_map(|(binding, label)| label.map(|label| (binding, label))).collect())
}

pub fn quota_identity(env: &AccountEnvironment, binding: &str) -> Result<(String, String), String> {
    let records = credentials(env)?;
    let (_, path, record) = binding_record(&records, binding)?;
    let filename = path.file_name().and_then(|v| v.to_str()).ok_or("CLIProxyAPI: nome de credencial inválido")?;
    let account_id = record["account_id"].as_str().ok_or("CLIProxyAPI: credencial sem conta ChatGPT")?;
    Ok((filename.to_owned(), account_id.to_owned()))
}

pub fn quota_id(binding: &str) -> String { format!("cliproxy-binding:{binding}") }

pub fn resolve_binding(accounts: &AccountService, binding: &str) -> Result<Value, String> {
    let (records, skipped) = read_credentials(&accounts.env)?;
    let (index, _, record) = binding_record(&records, binding).map_err(|error| missing(error, &skipped))?;
    let prefix = record["prefix"].as_str().filter(|p| PREFIX.is_match(p)).ok_or("CLIProxyAPI: conta vinculada sem prefixo válido")?;
    if records.iter().enumerate().any(|(i, (_, row))| i != index && row["prefix"] == prefix) {
        return Err("CLIProxyAPI: prefixo da conta vinculada compartilhado".into());
    }
    let found = match associated(accounts, &records) {
        Ok(found) => found,
        Err(_) => {
            if hangar_core::warn_limit::allow(None, "cliproxy_native_association") {
                tracing::warn!("CLIProxyAPI: login Codex ilegível; a conta vinculada foi conferida no proxy");
            }
            entries(Vec::new(), &records)
        }
    };
    found.entries.into_iter().find_map(|(entry, i)| (i == index).then_some(entry))
        .ok_or_else(|| "CLIProxyAPI: não consegui resolver a conta vinculada".into())
}

pub(crate) fn engine_binding(env: &AccountEnvironment, engine: &str) -> Option<String> {
    store::state(env).0.get(engine)?.get("cliproxy_binding")?.as_str().map(str::to_owned)
}

pub(crate) fn engine_bound_entry(accounts: &AccountService, engine: &str, requested: Option<&str>) -> Result<Option<(String, Value)>, String> {
    let engines = store::state(&accounts.env).0;
    let Some(saved) = engines.get(engine) else { return Ok(None) };
    let Some(binding) = saved["cliproxy_binding"].as_str() else { return Ok(None) };
    if !is_local(&accounts.env, saved["base_url"].as_str().unwrap_or(""))? {
        return Err("CLIProxyAPI: o endereço do motor vinculado não é mais o do proxy local".into());
    }
    let entry = resolve_binding(accounts, binding)?;
    let account = entry["account"].as_str().ok_or("CLIProxyAPI: conta vinculada sem identificador")?;
    if requested.is_some_and(|r| r != account) {
        return Err("Este motor está vinculado a outra conta ChatGPT. Use o motor da conta desejada.".into());
    }
    Ok(Some((binding.to_owned(), entry)))
}

pub fn engine_account(accounts: &AccountService, engine: &str, requested: Option<&str>) -> Result<Option<String>, String> {
    Ok(engine_bound_entry(accounts, engine, requested)?
        .and_then(|(_, entry)| entry["account"].as_str().map(str::to_owned))
        .or_else(|| requested.map(str::to_owned)))
}

/// As contas Codex do Hangar que casam com uma credencial, e as credenciais que sobram como contas só do proxy.
fn entries(visible: Vec<(String,PathBuf)>, records: &[(PathBuf,Value)]) -> Associated {
    let mut result = associate(visible, records);
    let taken: std::collections::HashSet<usize> = result.entries.iter().map(|(_, i)| *i).collect();
    let loose: Vec<(String, usize)> = records.iter().enumerate()
        .filter(|(i, (_, r))| !taken.contains(i) && r["type"] == "codex" && r["disabled"] != true)
        .filter_map(|(i, (_, r))| proxy_only_id(r).map(|id| (id, i))).collect();
    // Credencial solta com defeito fica de fora sozinha: nunca derruba as contas que estão boas. A duplicada vai
    // ao log e o `resolve` diz o motivo, em vez de a conta só sumir.
    let mut warned = std::collections::HashSet::new();
    for (id, i) in &loose {
        if loose.iter().filter(|(other, _)| other == id).count() > 1 {
            if warned.insert(id) {
                tracing::warn!(account = %id, "CLIProxyAPI: mais de uma credencial ativa para a mesma conta só do proxy; ela fica fora do seletor");
            }
            continue;
        }
        let record = &records[*i].1;
        let email = record["email"].as_str().unwrap_or("");
        let prefix = record["prefix"].as_str().filter(|p| PREFIX.is_match(p)
            && !records.iter().enumerate().any(|(j, (_, r))| j != *i && r["prefix"] == *p));
        result.entries.push((json!({"account":id,"credential_id":format!("cliproxy:{id}"),"email":email,"label":if email.is_empty() { id.as_str() } else { email },"prefix":prefix,"plan":record["plan_type"]}), *i));
    }
    result
}

fn check_prefix(entry: &Value, index: usize, records: &[(PathBuf, Value)]) -> Result<(), &'static str> {
    let prefix = entry["prefix"].as_str().filter(|s| PREFIX.is_match(s)).ok_or("CLIProxyAPI: conta sem prefixo válido; prepare as contas primeiro")?;
    if records.iter().enumerate().any(|(i, (_, r))| i != index && r["prefix"] == prefix) { return Err("CLIProxyAPI: prefixo compartilhado entre credenciais; prepare as contas primeiro"); }
    Ok(())
}

/// A conta de prefixo inválido ou repetido fica sem prefixo: o pedido dela poderia cair na conta de outra pessoa.
fn drop_bad_prefixes(found: &mut Associated, records: &[(PathBuf, Value)]) {
    for (entry, index) in &mut found.entries {
        if entry["prefix"].is_null() || entry["credential_id"].as_str().is_some_and(|c| c.starts_with("cliproxy:")) { continue; }
        if let Err(reason) = check_prefix(entry, *index, records) {
            found.problems.push((entry["account"].as_str().unwrap_or_default().to_owned(), reason.to_owned()));
            entry["prefix"] = Value::Null;
        }
    }
}

fn associate(visible: Vec<(String,PathBuf)>, records: &[(PathBuf,Value)]) -> Associated {
    let mut result = Associated::default();
    let mut matched: Vec<(String, PathBuf, usize)> = Vec::new();
    for (account_id, account_home) in visible {
        let auth = match fs::read(account_home.join("auth.json")) {
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes).ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue, Err(_) => None,
        };
        let Some(data) = auth else {
            let reason = format!("CLIProxyAPI: login Codex ilegível na conta {account_id}");
            result.problems.push((account_id, reason));
            continue;
        };
        let Some(id) = data["tokens"]["account_id"].as_str().filter(|s| !s.is_empty()) else { continue };
        let mut matches = records.iter().enumerate().filter(|(_, (_, r))| r["type"] == "codex" && r["account_id"] == id && r["disabled"] != true).map(|(i, _)| i);
        let Some(i) = matches.next() else { continue };
        if matches.next().is_some() {
            let reason = format!("CLIProxyAPI: mais de uma credencial ativa para a conta {account_id}");
            result.problems.push((account_id, reason));
            continue;
        }
        matched.push((account_id, account_home, i));
    }
    for (account_id, account_home, i) in &matched {
        let i = *i;
        if matched.iter().filter(|(_, _, other)| *other == i).count() > 1 {
            result.problems.push((account_id.clone(), format!("CLIProxyAPI: a mesma credencial corresponde a mais de uma conta Hangar (uma delas é {account_id})")));
            continue;
        }
        let record = &records[i].1;
        let email = record["email"].as_str().unwrap_or("");
        let prefix = if truthy(&record["prefix"]) { record["prefix"].clone() } else { Value::Null };
        let home = crate::accounts::catalog::resolved(account_home);
        result.entries.push((json!({"account":account_id,"credential_id":format!("codex:{}",home.display()),"email":email,"label":if email.is_empty() { account_id.as_str() } else { email },"prefix":prefix,"plan":record["plan_type"]}), i));
    }
    result
}

pub fn resolve(accounts: &AccountService, account: &str, home: Option<&str>) -> Result<Value,String> {
    if !crate::accounts::catalog::valid_name(account) { return Err("CLIProxyAPI: identificador de conta inválido".into()); }
    let (records, skipped) = read_credentials(&accounts.env)?;
    let mut found = if let Some(home) = home {
        let path = PathBuf::from(home);
        if home.contains(['\n','\r','\0']) || !path.is_absolute() { return Err("CLIProxyAPI: raiz Codex inválida".into()); }
        associate(vec![(account.into(),path)],&records)
    } else if is_proxy_only(account) {
        // Sem contas Codex na conta: a credencial continua achável depois que alguém cadastra a conta Codex dela.
        let duplicated = records.iter()
            .filter(|(_, r)| r["type"] == "codex" && r["disabled"] != true && proxy_only_id(r).as_deref() == Some(account))
            .count() > 1;
        if duplicated { return Err(format!("CLIProxyAPI: mais de uma credencial ativa para a conta {account}")); }
        entries(Vec::new(), &records)
    } else {
        associated(accounts, &records)?
    };
    drop_bad_prefixes(&mut found, &records);
    if let Some((_, reason)) = found.problems.into_iter().find(|(id, _)| id == account) { return Err(reason); }
    let entry = found.entries.into_iter().map(|(e, _)| e).find(|e|e["account"] == account)
        .ok_or_else(|| missing(format!("CLIProxyAPI: conta {account} desconhecida, desconectada ou desativada"), &skipped))?;
    if !truthy(&entry["prefix"]) { return Err("CLIProxyAPI: conta sem prefixo; prepare as contas primeiro".into()); }
    Ok(entry)
}

/// Planos que o ChatGPT atende em Ultra Fast (os mesmos que o proxy aceita para `ultrafast`).
const ULTRAFAST_PLANS: [&str; 2] = ["pro", "promax"];

/// A conta fixa pode pedir Ultra Fast: plano dela e a regra que repõe o `ultrafast` no config do proxy.
pub fn ultrafast(accounts: &AccountService, account: &str) -> bool {
    let rule = match hangar_cliproxy_setup::config::read(&accounts.env.home) {
        Ok(config) => config.is_some_and(|c| c.ultrafast_rule),
        Err(error) => { tracing::warn!(?error, "cliproxy: config ilegível; Ultra Fast fica de fora"); false }
    };
    rule && resolve(accounts, account, None).is_ok_and(|e| e["plan"].as_str().is_some_and(|p| ULTRAFAST_PLANS.contains(&p)))
}

pub fn prefix_model(model: &str, prefix: &str) -> Result<String,String> {
    static MODEL: LazyLock<regex::Regex> = LazyLock::new(||regex::Regex::new(r"\A[A-Za-z0-9][A-Za-z0-9_.:\[\]-]*\z").unwrap());
    if !PREFIX.is_match(prefix) { return Err("CLIProxyAPI: prefixo inválido".into()); }
    let model = model.strip_prefix(&format!("{prefix}/")).unwrap_or(model);
    if !MODEL.is_match(model) { return Err("CLIProxyAPI: modelo inválido ou prefixo de outra conta".into()); }
    Ok(format!("{prefix}/{model}"))
}

pub fn list_accounts(accounts: &AccountService) -> Result<Vec<Value>, String> { Ok(list_with_bindings(accounts, false)?.0) }

/// As contas para o seletor e, em frases, o que ficou de fora e por quê.
pub(crate) fn list_accounts_with_problems(accounts: &AccountService) -> Result<(Vec<Value>, Vec<String>), String> { list_with_bindings(accounts, false) }

pub(crate) fn list_quota_accounts(accounts: &AccountService) -> Result<Vec<Value>, String> { Ok(list_with_bindings(accounts, true)?.0) }

fn list_with_bindings(accounts: &AccountService, quota_only: bool) -> Result<(Vec<Value>, Vec<String>), String> {
    let (records, skipped) = read_credentials(&accounts.env)?;
    let mut found = match associated(accounts, &records) {
        Ok(found) => found,
        Err(_) if quota_only => {
            if hangar_core::warn_limit::allow(None, "cliproxy_quota_native_association") {
                tracing::warn!("CLIProxyAPI: associação Codex indisponível; cotas seguem pela identidade do proxy");
            }
            entries(Vec::new(), &records)
        }
        Err(error) => return Err(error),
    };
    if !quota_only { drop_bad_prefixes(&mut found, &records); }
    let listed = found.entries.into_iter().map(|(mut e, i)| {
        e["binding"] = json!(binding_id(&records[i].1));
        e
    }).collect();
    let problems = skipped.into_iter().map(|file| format!("CLIProxyAPI: credencial fora de uso, {file}"))
        .chain(found.problems.into_iter().map(|(_, reason)| reason)).collect();
    Ok((listed, problems))
}

fn management_path(env: &AccountEnvironment) -> PathBuf { env.home.join(".claude").join("cliproxy-management.key") }
pub fn management_key(env: &AccountEnvironment) -> Option<String> { fs::read_to_string(management_path(env)).ok().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) }
pub fn set_management_key(env: &AccountEnvironment, key: &str) -> Result<(), String> {
    let key = key.trim(); let path = management_path(env);
    if key.is_empty() { return match fs::remove_file(path) { Ok(()) => Ok(()), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()), Err(e) => Err(e.to_string()) }; }
    if !key.is_ascii() || key.contains(['\n','\r','\0']) { return Err("senha de gerenciamento só com caracteres ASCII, sem quebra de linha".into()); }
    fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    hangar_core::fs::atomic_write(&path,key.as_bytes()).map_err(|e| e.to_string())
}

fn unnamed(accounts: &AccountService) -> Result<Vec<(Value, PathBuf)>, String> {
    let records = credentials(&accounts.env)?;
    Ok(associated(accounts, &records)?.entries.into_iter().filter(|(e,_)| !truthy(&e["prefix"]) || e["prefix"].as_str().is_some_and(|s| LEGACY.is_match(s)))
        .map(|(e,i)| (e,records[i].0.clone())).collect())
}

pub fn prefix_from_email(email: &str, taken: &std::collections::HashSet<String>) -> Option<String> {
    static CLEAN: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new("[^a-z0-9_.-]+").unwrap());
    let email = email.trim().to_lowercase(); let (local, domain) = email.split_once('@').unwrap_or((&email,""));
    for raw in [local.to_owned(),format!("{local}-{}",domain.split('.').next().unwrap_or(""))] {
        let cleaned: String = CLEAN.replace_all(&raw,"-").trim_matches(['-','.','_']).chars().take(64).collect();
        if PREFIX.is_match(&cleaned) && !taken.contains(&cleaned) { return Some(cleaned); }
    }
    None
}

async fn name_accounts(accounts: &AccountService) -> Result<(), String> {
    let pending = unnamed(accounts)?;
    let Some(key) = management_key(&accounts.env) else { return Ok(()) };
    let Some(local) = local(&accounts.env)? else { return Ok(()) };
    if pending.is_empty() { return Ok(()); }
    if rejected(&key) { return Err("CLIProxyAPI recusou a senha de gerenciamento".into()); }
    let mut taken = credentials(&accounts.env)?.iter().filter_map(|(_,v)| v["prefix"].as_str().map(str::to_owned)).collect();
    static CLIENT: std::sync::OnceLock<Result<reqwest::Client, String>> = std::sync::OnceLock::new();
    let client = CLIENT
        .get_or_init(|| {
            hangar_core::net::http_client()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(std::time::Duration::from_secs(10))
                .build()
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)?;
    let mut errors = Vec::new(); let mut named = 0;
    for (entry, path) in &pending {
        let Some(prefix) = prefix_from_email(entry["email"].as_str().unwrap_or(""), &taken) else { errors.push(format!("{}: sem e-mail que sirva de nome",entry["label"].as_str().unwrap_or(""))); continue };
        let response = client.patch(format!("{}/v0/management/auth-files/fields",local.base_url)).header("X-Management-Key", &key)
            .json(&json!({"name":path.file_name().unwrap().to_string_lossy(),"prefix":prefix})).send().await
            .map_err(|_| "CLIProxyAPI não respondeu ao nomear as contas".to_owned())?;
        match response.status().as_u16() {
            401 => { note_rejected(&key); return Err("CLIProxyAPI recusou a senha de gerenciamento".into()); }
            403 => return Err("CLIProxyAPI bloqueou o gerenciamento (403): confira o remote-management no config".into()),
            200..=299 => { note_accepted(&key); taken.insert(prefix); named += 1; }
            code => errors.push(format!("{}: HTTP {code}",entry["label"].as_str().unwrap_or(""))),
        }
    }
    let mut stubborn: Vec<_> = unnamed(accounts)?.iter().filter_map(|(e,_)| e["email"].as_str().map(str::to_owned))
        .filter(|email| pending.iter().any(|(e,_)| e["email"] == *email) && prefix_from_email(email,&Default::default()).is_some()).collect();
    stubborn.sort(); stubborn.dedup();
    if named > 0 && !stubborn.is_empty() { errors.push(format!("o proxy aceitou o nome mas não o gravou em {}",stubborn.join(", "))); }
    if !errors.is_empty() { return Err(format!("{named} de {} contas nomeadas — {}",pending.len(),errors.join("; "))); }
    Ok(())
}

pub async fn naming(accounts: &AccountService) -> Value {
    let mut error = name_accounts(accounts).await.err();
    let count = match unnamed(accounts) { Ok(entries) => Some(entries.len()), Err(e) => { if error.is_none() { error = Some(e); } None } };
    // A tela já mostra este motivo: por ele a pessoa sabe qual conta ficou de fora, com as outras nomeadas.
    if let Ok((_, problems)) = list_accounts_with_problems(accounts) && !problems.is_empty() {
        error = Some(error.into_iter().chain(problems).collect::<Vec<_>>().join("; "));
    }
    json!({"unnamed_accounts":count,"management_key_set":management_key(&accounts.env).is_some(),"naming_error":error})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_binding_survives_a_relogin_and_refuses_ambiguous_credentials() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".cli-proxy-api");
        fs::create_dir_all(&dir).unwrap();
        let accounts = AccountService::new(AccountEnvironment::from_map([("HOME".into(), home.path().to_string_lossy().into_owned())].into()));
        let first = json!({"type":"codex","account_id":"acc-pro","email":"before@example.com","prefix":"pro"});
        let binding = binding_id(&first).unwrap();
        let after = json!({"type":"codex","account_id":"acc-pro","email":"after@example.com","prefix":"pro"});
        let plus = json!({"type":"codex","account_id":"acc-plus","email":"before@example.com","prefix":"plus"});
        fs::write(dir.join("new.json"), after.to_string()).unwrap();
        fs::write(dir.join("plus.json"), plus.to_string()).unwrap();
        assert_eq!(resolve_binding(&accounts, &binding).unwrap()["prefix"], "pro");
        fs::write(dir.join("duplicate.json"), first.to_string()).unwrap();
        assert!(resolve_binding(&accounts, &binding).is_err());
    }

    #[test]
    fn bound_motors_cannot_share_or_replace_each_others_account() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".cli-proxy-api");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(home.path().join(".claude")).unwrap();
        fs::write(dir.join("config.yaml"), "host: 127.0.0.1\nport: 8317\napi-keys:\n  - dummy\n").unwrap();
        let pro = json!({"type":"codex","account_id":"acc-pro","email":"pro@example.test","prefix":"pro","plan_type":"pro"});
        let plus = json!({"type":"codex","account_id":"acc-plus","email":"plus@example.test","prefix":"plus","plan_type":"plus"});
        fs::write(dir.join("pro.json"), pro.to_string()).unwrap();
        fs::write(dir.join("plus.json"), plus.to_string()).unwrap();
        let accounts = AccountService::new(AccountEnvironment::from_map([("HOME".into(), home.path().to_string_lossy().into_owned())].into()));
        let models = [json!({"id":"pro/gpt-6.2-sol"}), json!({"id":"plus/gpt-6.2-sol"})];
        let make = |record: &Value| json!({"base_url":"http://127.0.0.1:8317","api_key":"dummy","model":"gpt-6.2-sol",
            "cliproxy_binding":binding_id(record).unwrap()}).as_object().unwrap().clone();
        assert!(store::create(&accounts, "gpt-pro", make(&pro), Some(&models)).unwrap());
        assert!(store::create(&accounts, "gpt-plus", make(&plus), Some(&models)).unwrap());
        let (pro_binding, pro_entry) = engine_bound_entry(&accounts, "gpt-pro", None).unwrap().unwrap();
        let (_, plus_entry) = engine_bound_entry(&accounts, "gpt-plus", None).unwrap().unwrap();
        assert_eq!(pro_entry["plan"], "pro");
        assert_eq!(plus_entry["plan"], "plus");
        assert!(engine_bound_entry(&accounts, "gpt-pro", plus_entry["account"].as_str()).is_err());
        let selected = super::super::environment::Selection { account: pro_entry["account"].as_str(),
            account_base: Some("http://127.0.0.1:8317"), binding: Some(&pro_binding), ..Default::default() };
        let env = super::super::environment::derive(&accounts, "gpt-pro", selected).unwrap();
        assert_eq!(env["ANTHROPIC_MODEL"], "pro/gpt-6.2-sol");
        assert!(store::put(&accounts, "gpt-pro", json!({"subagent_model":"gpt-unknown"}).as_object().unwrap().clone(), Some(&models)).is_err());
        assert_eq!(store::state(&accounts.env).0["gpt-pro"]["cliproxy_binding"], pro_binding);
    }

    #[test]
    fn a_broken_credential_file_leaves_the_other_accounts_working_and_says_which_one() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".cli-proxy-api");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.yaml"), "host: 127.0.0.1\nport: 8317\napi-keys:\n  - dummy\n").unwrap();
        let good = json!({"type":"codex","account_id":"acc-1","email":"ana@example.test","prefix":"ana"});
        // `disabled` ilegível não prova que o proxy a ignora: o prefixo dela segue ocupado.
        let odd = json!({"type":"codex","account_id":"acc-2","email":"bia@example.test","prefix":"bia","disabled":"sim"});
        let twin = json!({"type":"codex","account_id":"acc-3","email":"caio@example.test","prefix":"bia"});
        fs::write(dir.join("good.json"), good.to_string()).unwrap();
        fs::write(dir.join("odd.json"), odd.to_string()).unwrap();
        fs::write(dir.join("twin.json"), twin.to_string()).unwrap();
        fs::write(dir.join("torn.json"), "{\"type\":\"codex\"").unwrap();
        let accounts = AccountService::new(AccountEnvironment::from_map([("HOME".into(), home.path().to_string_lossy().into_owned())].into()));

        let binding = binding_id(&good).unwrap();
        assert_eq!(resolve_binding(&accounts, &binding).unwrap()["prefix"], "ana");
        assert!(resolve_binding(&accounts, &binding_id(&twin).unwrap()).is_err());
        assert!(quota_bindings(&accounts.env).unwrap().iter().any(|(id, _)| *id == binding));
        let (listed, problems) = list_accounts_with_problems(&accounts).unwrap();
        assert!(listed.iter().any(|row| row["email"] == "ana@example.test" && row["prefix"] == "ana"));
        assert!(listed.iter().all(|row| row["email"] != "bia@example.test"));
        assert!(["odd.json", "torn.json"].iter().all(|file| problems.iter().any(|reason| reason.contains(file))), "{problems:?}");
        // A conta que faltou pode ser a do arquivo quebrado: a recusa aponta para ele.
        let error = resolve(&accounts, &proxy_only_id(&json!({"account_id":"acc-4"})).unwrap(), None).unwrap_err();
        assert!(error.contains("torn.json"), "{error}");
    }

    /// O proxy segue o link: a conta de lá disputa o prefixo mesmo sem ser usada aqui.
    #[cfg(unix)]
    #[test]
    fn a_linked_credential_is_not_used_but_its_prefix_still_counts() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".cli-proxy-api");
        fs::create_dir_all(&dir).unwrap();
        let record = |id: &str, prefix: &str| json!({"type":"codex","account_id":id,"email":format!("{id}@example.test"),"prefix":prefix});
        let (alone, twin, linked) = (record("acc-1", "ana"), record("acc-2", "bia"), record("acc-3", "bia"));
        fs::write(dir.join("alone.json"), alone.to_string()).unwrap();
        fs::write(dir.join("twin.json"), twin.to_string()).unwrap();
        fs::write(home.path().join("outside"), linked.to_string()).unwrap();
        std::os::unix::fs::symlink(home.path().join("outside"), dir.join("linked.json")).unwrap();
        std::os::unix::fs::symlink(home.path().join("nowhere"), dir.join("dangling.json")).unwrap();
        let accounts = AccountService::new(AccountEnvironment::from_map([("HOME".into(), home.path().to_string_lossy().into_owned())].into()));

        assert_eq!(resolve_binding(&accounts, &binding_id(&alone).unwrap()).unwrap()["prefix"], "ana");
        assert!(resolve_binding(&accounts, &binding_id(&twin).unwrap()).is_err());
        assert!(resolve(&accounts, &proxy_only_id(&twin).unwrap(), None).is_err());
        let (listed, problems) = list_accounts_with_problems(&accounts).unwrap();
        assert!(listed.iter().all(|row| row["email"] != "acc-3@example.test"), "{listed:?}");
        assert!(["linked.json", "dangling.json"].iter().all(|file| problems.iter().any(|reason| reason.contains(file))), "{problems:?}");
    }

    #[test]
    fn a_broken_codex_account_never_takes_the_others_out() {
        let home = tempfile::tempdir().unwrap();
        let account = |name: &str, auth: &str| {
            let dir = home.path().join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("auth.json"), auth).unwrap();
            (name.to_owned(), dir)
        };
        let login = |id: &str| json!({"tokens":{"account_id":id}}).to_string();
        let record = |id: &str, prefix: &str| json!({"type":"codex","account_id":id,"email":format!("{prefix}@example.test"),"prefix":prefix});
        let records = [record("acc-good", "good"), record("acc-twice", "twice"), record("acc-both", "both"), record("acc-both", "both2")]
            .map(|row| (PathBuf::from("x.json"), row));
        let found = entries(vec![
            account("good", &login("acc-good")), account("torn", "{"),
            account("twice-a", &login("acc-twice")), account("twice-b", &login("acc-twice")), account("both", &login("acc-both")),
        ], &records);
        assert!(found.entries.iter().any(|(entry, i)| entry["account"] == "good" && *i == 0));
        let mut out: Vec<_> = found.problems.iter().map(|(id, _)| id.as_str()).collect();
        out.sort_unstable();
        assert_eq!(out, ["both", "torn", "twice-a", "twice-b"]);
        assert!(found.entries.iter().all(|(entry, _)| !out.iter().any(|id| entry["account"] == *id)));
        // A credencial em dúvida segue utilizável como conta só do proxy.
        assert!(found.entries.iter().any(|(entry, i)| *i == 1 && is_proxy_only(entry["account"].as_str().unwrap())));
    }

    #[test]
    fn a_proxy_only_account_with_two_active_credentials_says_why_instead_of_vanishing() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".cli-proxy-api");
        fs::create_dir_all(&dir).unwrap();
        let record = json!({"type":"codex","account_id":"acc-1","email":"ana@example.com","prefix":"ana"});
        fs::write(dir.join("a.json"), record.to_string()).unwrap();
        let accounts = AccountService::new(AccountEnvironment::from_map([("HOME".into(), home.path().to_string_lossy().into_owned())].into()));
        let id = proxy_only_id(&record).unwrap();
        assert_eq!(resolve(&accounts, &id, None).unwrap()["account"], id.as_str());
        fs::write(dir.join("b.json"), json!({"type":"codex","account_id":"acc-1","email":"ana@example.com","prefix":"ana2"}).to_string()).unwrap();
        let error = resolve(&accounts, &id, None).unwrap_err();
        assert!(error.contains("mais de uma credencial ativa"), "{error}");
    }
}
