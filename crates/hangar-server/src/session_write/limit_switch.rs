//! A sessão Claude que para no limite de uso da conta reabre sozinha na conta de mais folga, pela
//! mesma reabertura do `/conta`, e recebe pela fila um recado para continuar de onde parou. O login recusado
//! pela API passa pelo mesmo vigia: reabre uma vez na mesma conta e, se recusar de novo, muda de conta.
use std::collections::BTreeMap;
use std::sync::{Arc,Mutex};

use futures_util::future::BoxFuture;
use hangar_auto_continue::{Cap,Ledger,Source,StopKind};
use hangar_session_open_policy::LOGIN_SPENT_S;
pub use hangar_session_open_policy::{SpentAccounts, SpentMark};
use serde_json::Value;

use crate::routes::AppState;
use crate::runtime::gateway::{AuthHit,LimitHit,RuntimeRegistry};
use crate::runtime::protocol::UsageLimit;
use crate::session_open::{Account,AccountSource,AgentProvider,ChangeReason,SessionChange,SessionSpec};

/// Recusas do login da conta (refazer o login a resolve), não da conta suspensa ou fora da organização.
pub(crate) const LOGIN_REFUSALS:[&str;4] = ["authentication_failed","api_401",
    crate::runtime::gateway::WAKE_LOGIN_NEEDED,crate::runtime::claude_reopen::RELAUNCH_LOGIN_REFUSED];

pub(crate) fn login_refusal(code:&str) -> bool { LOGIN_REFUSALS.contains(&code) }

/// O que fazer com a sessão que bateu o limite.
#[derive(Debug,PartialEq)]
pub enum Decision { Switch { path:String, label:String }, Stay(&'static str) }

/// Contas que já bateram o limite, até a janela delas voltar: não são escolhidas de novo nesse prazo.
/// Gravadas ao lado do cache de cotas: o cache velho depois de um reinício mostraria a conta esgotada com folga.
#[derive(Default)]
pub struct Spent { spent:Mutex<SpentAccounts>, file:Option<std::path::PathBuf> }

/// Quando a credencial da conta foi gravada, se ela tem com o que subir o Claude.
pub fn relogin_at(dir:&str) -> Option<f64> {
    let home = std::path::Path::new(dir);
    if !crate::accounts::claude_refresh::has_login(home) { return None; }
    crate::accounts::claude_refresh::login_facts(home).written_at
}

fn resolved_path(path: &str) -> String {
    crate::accounts::catalog::resolved(std::path::Path::new(path))
        .to_string_lossy()
        .into_owned()
}

/// Normaliza a chave da conta em `limit-spent.json` no formato canônico por credencial
/// (`claude:<real>`, `codex:<real>`, `antigravity:<real>`, `kimi:<provider>`). Chaves legadas sem prefixo
/// são tratadas como contas Claude.
pub(crate) fn spent_key(key: &str) -> String {
    if let Some(rest) = key.strip_prefix("claude:") {
        format!("claude:{}", resolved_path(rest))
    } else if let Some(rest) = key.strip_prefix("codex:") {
        format!("codex:{}", resolved_path(rest))
    } else if let Some(rest) = key.strip_prefix("antigravity:") {
        format!("antigravity:{}", resolved_path(rest))
    } else if key.starts_with("kimi:") {
        key.to_owned()
    } else {
        format!("claude:{}", resolved_path(key))
    }
}

fn claude_dir_of_key(key: &str) -> Option<&str> {
    if let Some(rest) = key.strip_prefix("claude:") {
        Some(rest)
    } else if key.starts_with("codex:") || key.starts_with("antigravity:") || key.starts_with("kimi:") {
        None
    } else {
        Some(key)
    }
}

/// As marcas que ainda valem: a de login recusado sai quando o login Claude foi refeito depois dela.
/// Outros provedores (`codex:`, `antigravity:`, `kimi:`) preservam a marca sem consultar `claude_refresh`.
pub fn without_relogged(spent:SpentAccounts) -> SpentAccounts {
    spent
        .into_iter()
        .filter(|(key, mark)| {
            let Some(dir) = claude_dir_of_key(key) else {
                return true;
            };
            !mark.relogged(|| relogin_at(dir))
        })
        .collect()
}

/// Expõe entradas `claude:<real_path>` também sob `<real_path>` para o `hangar-session-open-policy`.
pub fn expose_claude_paths(mut spent: SpentAccounts) -> SpentAccounts {
    let aliases: Vec<(String, SpentMark)> = spent
        .iter()
        .filter_map(|(key, mark)| key.strip_prefix("claude:").map(|path| (path.to_owned(), *mark)))
        .collect();
    for (path, mark) in aliases {
        spent.entry(path).or_insert(mark);
    }
    spent
}

/// Só leitura de cota posterior ao limite mais recente libera a conta; marca sem hora não é liberada por leitura.
fn latest_at(old: Option<f64>, new: Option<f64>) -> Option<f64> {
    old.zip(new).map(|(old, new)| old.max(new))
}

fn merge_spent_mark(old: SpentMark, new: SpentMark) -> SpentMark {
    match (old, new) {
        (
            SpentMark::Recorded { until: old_u, at: old_at, login: old_login },
            SpentMark::Recorded { until: new_u, at: new_at, login: new_login },
        ) => SpentMark::Recorded {
            until: old_u.max(new_u),
            at: latest_at(old_at, new_at),
            login: old_login.zip(new_login).map(|(a, b)| a.max(b)),
        },
        (_, other) => other,
    }
}

/// O formato antigo não dizia quando bateu: a data do arquivo é uma referência conservadora.
pub fn read_spent(file:&std::path::Path) -> SpentAccounts {
    let file = match std::fs::File::open(file) {
        Ok(file)=>file,
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound { tracing::warn!(code="limit_spent_read_failed",kind=?error.kind(),"contas gastas ilegíveis; começam vazias"); }
            return Default::default();
        },
    };
    let at = file.metadata().ok().and_then(|m|m.modified().ok())
        .and_then(|at|at.duration_since(std::time::UNIX_EPOCH).ok()).map(|at|at.as_secs_f64());
    let raw:SpentAccounts = serde_json::from_reader(file).unwrap_or_else(|error| {
        tracing::warn!(code="limit_spent_read_failed",error = &error as &dyn std::error::Error,"contas gastas ilegíveis; começam vazias");
        Default::default()
    });
    let mut normalized = SpentAccounts::new();
    for (raw_key, mut mark) in raw {
        if let SpentMark::Legacy(until) = mark {
            // A marca curta antiga também pode ser de login recusado; sem a causa, conserva a proteção.
            mark = SpentMark::Recorded {until,at:at.filter(|at|until > *at + LOGIN_SPENT_S),login:None};
        }
        let key = spent_key(&raw_key);
        normalized
            .entry(key)
            .and_modify(|existing| *existing = merge_spent_mark(*existing, mark))
            .or_insert(mark);
    }
    normalized
}

impl Spent {
    /// Ilegível ou ausente começa vazio: no pior caso a conta esgotada recusa de novo e é marcada outra vez.
    pub fn at(file:std::path::PathBuf) -> Self {
        let spent = read_spent(&file);
        Self { spent:Mutex::new(spent),file:Some(file) }
    }
}

impl Spent {
    pub fn mark_limit(&self,dir:&str,until:f64,at:f64,window:&str) {
        // Só as janelas que a leitura da cota mostra podem ser liberadas por ela; as outras esperam o reset.
        let recoverable = matches!(window,"five_hour" | "seven_day" | "antigravity" | "kimi" | "5h" | "7d" | "primary" | "secondary");
        self.store(dir,SpentMark::Recorded {until,at:recoverable.then_some(at),login:None},at);
    }

    pub fn mark(&self,dir:&str,until:f64,now:f64) {
        // Cota disponível não prova que a autenticação voltou a funcionar.
        self.store(dir,SpentMark::Recorded {until,at:None,login:None},now);
    }

    /// Credencial recusada: a credencial regravada depois, com token, prova o login de volta.
    pub fn mark_login(&self,dir:&str,until:f64,now:f64) {
        self.store(dir,SpentMark::Recorded {until,at:None,login:Some(now)},now);
    }

    fn store(&self,dir:&str,mark:SpentMark,now:f64) {
        let Ok(mut spent) = self.spent.lock() else { return };
        let key = spent_key(dir);
        // Marca ainda valendo não encurta o prazo nem perde a proteção do login recusado; junta com um
        // limite, o login refeito não a libera.
        let mark = match (spent.get(&key).copied(),mark) {
            (Some(SpentMark::Recorded {until:old,at:old_at,login:old_login}),SpentMark::Recorded {until,at,login}) if old > now =>
                SpentMark::Recorded {until:until.max(old),at:latest_at(old_at,at),login:old_login.zip(login).map(|(old,new)|old.max(new))},
            _=>mark,
        };
        spent.insert(key,mark);
        let Some(file) = &self.file else { return };
        let saved = file.parent().map_or(Ok(()),std::fs::create_dir_all)
            .and_then(|()|crate::runtime::queue::atomic_write(file,&serde_json::to_vec(&*spent).unwrap_or_default()));
        if let Err(error) = saved { tracing::warn!(code="limit_spent_write_failed",kind=?error.kind(),"conta gasta não gravada; vale até o reinício"); }
    }
    #[cfg(test)]
    pub fn is_spent(&self,dir:&str,now:f64) -> bool {
        self.blocks(dir,None,now)
    }
    /// Marca que nenhuma leitura de cota libera: só o prazo (ou, no Claude, o login refeito).
    fn blocks_until_reset(&self,dir:&str,now:f64) -> bool {
        let recoverable = self.spent.lock().ok().and_then(|spent|spent.get(&spent_key(dir)).copied())
            .is_some_and(|mark|matches!(mark,SpentMark::Recorded { at:Some(_),.. }));
        !recoverable && self.blocks(dir,None,now)
    }
    fn blocks(&self,dir:&str,row:Option<&Value>,now:f64) -> bool {
        let key = spent_key(dir);
        let mark = self.spent.lock().ok().and_then(|spent|spent.get(&key).copied());
        mark.is_some_and(|mark| {
            mark.blocking_until(row,now).is_some()
                && claude_dir_of_key(&key).is_none_or(|claude_dir| !mark.relogged(||relogin_at(claude_dir)))
        })
    }
}

/// A última mensagem da conversa principal no fim do transcript; as linhas de controle e as do subagente não contam.
pub fn last_main_line(tail:&str) -> Option<Value> {
    tail.lines().rev().filter_map(|line|serde_json::from_str::<Value>(line).ok()).find(is_main_line)
}

pub fn is_main_line(line:&Value) -> bool {
    matches!(line["type"].as_str(),Some("user" | "assistant")) && line["isSidechain"] != true
}

/// A última mensagem da conversa principal, se for um erro da API.
fn last_api_error(tail:&str) -> Option<Value> {
    let last = last_main_line(tail)?;
    (last["type"] == "assistant" && last["isApiErrorMessage"] == true).then_some(last)
}

pub use hangar_claude_engine::auth_error;

/// A recusa no fim do transcript e a hora em que a linha foi gravada (segundos), quando ela diz.
pub fn transcript_auth_error(tail:&str) -> Option<(String,Option<f64>)> {
    let last = last_api_error(tail)?;
    Some((auth_error(last["error"].as_str(),None)?,line_at(&last)))
}

pub fn line_at(line:&Value) -> Option<f64> {
    line["timestamp"].as_str().and_then(|ts|chrono::DateTime::parse_from_rfc3339(ts).ok()).map(|ts|ts.timestamp_millis() as f64 / 1000.0)
}

/// A última mensagem da conversa principal no fim do transcript, se for o aviso de limite do plano ainda valendo.
/// `apiErrorParams` é do CLI de hoje; `quotaLimits` recusado, do antigo. O aperto temporário não traz nenhum.
pub fn transcript_limit(tail:&str,now:f64) -> Option<UsageLimit> { transcript_limit_at(tail,now).map(|(limit,_)|limit) }

/// O aviso e a hora em que a linha foi gravada (segundos), quando ela diz.
pub fn transcript_limit_at(tail:&str,now:f64) -> Option<(UsageLimit,Option<f64>)> {
    let last = last_api_error(tail)?;
    let params = &last["apiErrorParams"]["rate_limit_info"];
    let info = if last["apiError"] == "usage_limit_reached" && params.is_object() { params }
        else if last["apiError"].is_null() && last["error"] == "rate_limit" && last["quotaLimits"]["status"] == "rejected" { &last["quotaLimits"] }
        else { return None };
    let limit = UsageLimit::from_info(info);
    limit.resets_at.is_none_or(|reset|reset > now).then_some((limit,line_at(&last)))
}

/// O fim do arquivo basta: depois do aviso só vêm linhas de controle curtas.
const TAIL_BYTES:u64 = 64 * 1024;

pub fn file_limit(path:&std::path::Path,now:f64) -> Option<UsageLimit> { file_limit_at(path,now).map(|(limit,_)|limit) }

pub fn file_limit_at(path:&std::path::Path,now:f64) -> Option<(UsageLimit,Option<f64>)> {
    transcript_limit_at(&file_tail(path)?,now)
}

pub fn file_auth_error_at(path:&std::path::Path) -> Option<(String,Option<f64>)> { transcript_auth_error(&file_tail(path)?) }

pub fn file_tail(path:&std::path::Path) -> Option<String> {
    use std::io::{Read,Seek,SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(size.saturating_sub(TAIL_BYTES))).ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    Some(String::from_utf8_lossy(&tail).into_owned())
}

/// A mesma escolha da abertura (`quotas::suggestion`): a conta Claude lida de mais folga, fora a atual e as
/// gastas nesta janela; cheia (99% ou mais) não serve.
pub fn decide(spec:&SessionSpec,current:&str,catalog:&Value,quotas:&[Value],spent:&Spent,now:f64) -> Decision {
    if spec.provider != AgentProvider::Claude { return Decision::Stay("limit_switch_not_claude"); }
    if matches!(spec.account,Account::Engine{..}) { return Decision::Stay("limit_switch_engine"); }
    let known:Vec<String> = catalog.as_array().into_iter().flatten().filter_map(|row|row["path"].as_str().map(resolved_path)).collect();
    let current = resolved_path(current);
    let rows:Vec<Value> = quotas.iter().filter(|row|row["id"].as_str().and_then(|id|id.strip_prefix("claude:")).is_some_and(|path| {
        let path = resolved_path(path);
        path != current && known.contains(&path) && !spent.blocks(&path,Some(row),now)
    })).cloned().collect();
    match crate::accounts::quotas::suggestion(&rows,now) {
        Some(best) if best["folga"].as_f64().is_some_and(|room|room > 100.0 - super::account::FULL_PCT) =>
            Decision::Switch { path:best["path"].as_str().unwrap_or_default().to_owned(),label:best["label"].as_str().unwrap_or_default().to_owned() },
        _=>Decision::Stay("limit_switch_no_room"),
    }
}

/// Por que nenhuma conta serviu (`events::HEALTH` de `limit_switch_no_room`) e, em faixas, quantas havia em cada
/// situação. Cada conta fora a atual para na primeira etapa que a barra (login, gasta, cota lida, janela, cheia); a
/// causa é a etapa mais adiante a que alguma chegou.
#[cfg(test)]
fn no_room(current:&str,catalog:&Value,quotas:&[Value],logged_in:impl Fn(&str)->bool,spent:&Spent,now:f64) -> (&'static str,Vec<(&'static str,String)>) {
    let current = resolved_path(current);
    let others:Vec<String> = catalog.as_array().into_iter().flatten().filter_map(|row|row["path"].as_str().map(resolved_path))
        .filter(|path|*path != current).collect();
    let (mut no_login,mut gasta,mut unread,mut no_window,mut full) = (0u64,0u64,0u64,0u64,0u64);
    for path in &others {
        let row = quotas.iter().find(|row|row["id"].as_str().and_then(|id|id.strip_prefix("claude:")).is_some_and(|id|resolved_path(id) == *path));
        if !logged_in(path) { no_login += 1; }
        else if spent.blocks(path,row,now) { gasta += 1; }
        else { match row {
            Some(row) if row["estado"] == "lida" => if crate::accounts::quotas::suggestion(std::slice::from_ref(row),now).is_some() { full += 1 } else { no_window += 1 },
            _ => unread += 1,
        } }
    }
    let cause = if others.is_empty() { "no_other_account" } else if full > 0 { "all_full" } else if no_window > 0 { "quota_no_window" }
        else if unread > 0 { "quota_unread" } else if gasta > 0 { "all_spent" } else { "no_login" };
    let band = |n:u64|hangar_telemetry::events::count_band(n).as_str().to_owned();
    (cause,vec![("accounts",band(others.len() as u64)),("no_login",band(no_login)),("spent",band(gasta)),("quota_unread",band(unread + no_window)),("full",band(full))])
}

/// Vai à sessão pela fila, depois de reaberta: sem ele a conversa ficaria parada no aviso de limite.
pub const CONTINUE:&str = hangar_auto_continue::text::LIMIT;

/// O detalhe do `limit_switch_failed` quando a corrente do registro barrou a reabertura; os outros tetos
/// levam o código deles depois de `:`, e o texto da tela é outro.
pub const CAPPED:&str = "auto_continue_capped";

fn capped_detail(cap:Cap) -> String {
    if cap == Cap::Chain { CAPPED.to_owned() } else { format!("{CAPPED}:{}",cap.code()) }
}

/// Eventos lidos do fim da conversa para achar quem começou o turno parado.
const TURN_EVENTS:usize = 400;
const TURN_BYTES:u64 = 8 * 1024 * 1024;

/// O turno no fim da conversa começou por um "continue" do próprio Hangar. `None`: nenhuma mensagem do usuário
/// na janela lida.
pub fn turn_auto_continued(events:&[hangar_api::chat::ChatEvent]) -> Option<bool> {
    events.iter().rev().find(|event|event.kind == hangar_api::chat::ChatKind::UserMsg)
        .map(|event|{
            let stripped = hangar_conversation_transfer::strip_inline_dossier(event.text.as_deref().unwrap_or_default());
            hangar_auto_continue::text::is_auto_continue(&stripped)
        })
}

fn quota_max_pct(row: &Value) -> Option<f64> {
    if row["estado"] != "lida" {
        return None;
    }
    row["janelas"]
        .as_array()?
        .iter()
        .filter(|w| w["por_modelo"] != true)
        .filter_map(|w| w["pct"].as_f64().filter(|pct| pct.is_finite()))
        .reduce(f64::max)
}

fn harness_of_provider(provider: AgentProvider) -> Option<hangar_limit_switch::Harness> {
    match provider {
        AgentProvider::Claude => Some(hangar_limit_switch::Harness::Claude),
        AgentProvider::Antigravity => Some(hangar_limit_switch::Harness::Antigravity),
        AgentProvider::Codex => Some(hangar_limit_switch::Harness::Codex),
        AgentProvider::Kimi => Some(hangar_limit_switch::Harness::Kimi),
        _ => None,
    }
}

fn transcript_provider_of(provider: AgentProvider) -> Option<crate::transcript::Provider> {
    match provider {
        AgentProvider::Claude => Some(crate::transcript::Provider::Claude),
        AgentProvider::Antigravity => Some(crate::transcript::Provider::Antigravity),
        AgentProvider::Codex => Some(crate::transcript::Provider::Codex),
        AgentProvider::Kimi => Some(crate::transcript::Provider::Kimi),
        _ => None,
    }
}

fn no_room_candidates(
    candidates: &[hangar_limit_switch::Candidate],
    current_harness: hangar_limit_switch::Harness,
    current_id: &str,
    config: &hangar_limit_switch::LimitSwitchConfig,
) -> (&'static str, Vec<(&'static str, String)>) {
    // Mesmo escopo da escolha: conta que a configuração vetou não é falta de login nem de folga.
    let others: Vec<&hangar_limit_switch::Candidate> = candidates
        .iter()
        .filter(|c| {
            c.credential_id != current_id
                && (config.allow_cross_harness || c.harness == current_harness)
                && !config.disabled_accounts.iter().any(|d| d == &c.credential_id)
        })
        .collect();
    let (mut no_login, mut gasta, mut unread, mut full) = (0u64, 0u64, 0u64, 0u64);
    for cand in &others {
        if !cand.logged_in {
            no_login += 1;
        } else if cand.spent {
            gasta += 1;
        } else if let Some(pct) = cand.max_pct {
            if pct >= super::account::FULL_PCT || !pct.is_finite() {
                full += 1;
            }
        } else {
            unread += 1;
        }
    }
    let cause = if others.is_empty() {
        "no_other_account"
    } else if full > 0 {
        "all_full"
    } else if unread > 0 {
        "quota_unread"
    } else if gasta > 0 {
        "all_spent"
    } else {
        "no_login"
    };
    let band = |n: u64| hangar_telemetry::events::count_band(n).as_str().to_owned();
    (
        cause,
        vec![
            ("accounts", band(others.len() as u64)),
            ("no_login", band(no_login)),
            ("spent", band(gasta)),
            ("quota_unread", band(unread)),
            ("full", band(full)),
        ],
    )
}

fn transcript_turn_auto(provider: crate::transcript::Provider, path:&std::path::Path) -> Option<bool> {
    let events = crate::transcript::history::merged_history_capped(&crate::transcript::HistoryRequest {
        provider,jsonl:path.to_path_buf(),queue:None,limit:Some(TURN_EVENTS),tail_window:crate::transcript::TAIL_WINDOW,
    },TURN_BYTES).ok()?;
    turn_auto_continued(&events)
}

/// A chave do teto "uma vez por aviso". Sem o reset, o aviso não tem identidade própria: cada um leva a hora
/// em que chegou, e quem segura o repetido é a corrente, como no login.
fn limit_key(hit:&LimitHit,now:f64) -> String {
    let account = hit.account.as_deref().unwrap_or_default();
    match hit.limit.resets_at {
        Some(reset)=>format!("limit:{account}:{}:{reset}",hit.limit.window),
        None=>format!("limit:{account}:{}:at:{now}",hit.limit.window),
    }
}

/// Janela sem reset conhecido fica gasta por cinco horas, a menor das janelas.
const UNKNOWN_RESET_S:f64 = 5.0 * 3600.0;

/// Conta recusada não volta a ser destino por este prazo: sem isso, duas contas recusadas revezariam sem fim.

/// Recusa nova depois deste prazo vale outra reabertura: a anterior funcionou.
const LOGIN_RETRY_WINDOW_S:f64 = 600.0;

/// A sessão da bancada (`bench_env`) para no limite e no login recusado sem trocar conta nem agente.
const BENCH_STAYS:&str = "limit_switch_bench";

/// Resultado da reabertura pedida ao servidor.
#[derive(Debug,PartialEq)]
pub enum Reopen { Done, NotRust, Busy(String), Failed(String) }

/// Tentativas da reabertura recusada por sessão ocupada, com `Host::pause` entre elas.
const BUSY_TRIES:usize = 20;

/// Conta conhecida na máquina avaliada pelo vigia multi-harness.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountEntry {
    pub credential_id: String,
    pub harness: hangar_limit_switch::Harness,
    pub label: String,
    pub logged_in: bool,
}

/// O que a troca usa do servidor; nos testes, um falso que registra as chamadas.
pub trait Host: Send + Sync {
    /// `None`: o arquivo existe e não se lê; ele pode guardar "desligada", então nada troca.
    fn config(&self) -> BoxFuture<'_, Option<hangar_limit_switch::LimitSwitchConfig>>;
    fn spec<'a>(&'a self,name:&'a str) -> BoxFuture<'a,Option<Result<SessionSpec,String>>>;
    /// A pasta de conta Claude de verdade (`None` = a padrão do servidor).
    fn account_dir(&self,config_dir:Option<&str>) -> String;
    /// ID canônico de credencial da sessão atual (`claude:<real>`, `antigravity:<real>`, `codex:<real>`, `kimi:<provider>`).
    fn spec_credential_id<'a>(&'a self, name: &'a str, spec: &'a SessionSpec) -> BoxFuture<'a, String>;
    /// ID canônico de credencial a partir do `LimitHit` (`provider` + `account`).
    fn hit_credential_id<'a>(&'a self, provider: &'a str, account: Option<&'a str>) -> BoxFuture<'a, String>;
    /// Contas conhecidas dos quatro harnesses na máquina.
    fn accounts(&self) -> BoxFuture<'_, Result<Vec<AccountEntry>, String>>;
    /// Quando o Antigravity pode ser destino e o `hangar-quota.json` está ausente/velho, atualiza sob demanda.
    fn refresh_antigravity_quota_if_stale(&self) -> BoxFuture<'_, ()>;
    fn quotas(&self) -> BoxFuture<'_,Result<Vec<Value>,String>>;
    /// Modelo e esforço padrão salvos em `session-defaults.json` para o harness destino.
    fn harness_defaults(&self, harness: hangar_limit_switch::Harness) -> (Option<String>, Option<String>);
    fn reopen<'a>(&'a self,name:&'a str,spec:&'a SessionSpec,path:&'a str) -> BoxFuture<'a,Reopen>;
    /// Transferência universal (cross-harness ou intra-harness fora do Claude).
    fn transfer<'a>(&'a self, name: &'a str, credential_id: &'a str, model: Option<String>, effort: Option<String>) -> BoxFuture<'a, Reopen>;
    /// A reabertura na mesma conta, como o Recarregar: o processo novo relê o login do disco.
    fn reload<'a>(&'a self,name:&'a str) -> BoxFuture<'a,Reopen>;
    /// A conta tem login gravado; a recusa da API apaga o dela.
    fn logged_in(&self,path:&str) -> bool;
    /// A fila da sessão, segurada desde o aviso de limite, volta a entregar.
    fn release<'a>(&'a self,name:&'a str) -> BoxFuture<'a,()>;
    /// A espera entre duas tentativas com a sessão ocupada.
    fn pause(&self) -> BoxFuture<'_,()>;
    /// Por que a sessão ficou parada, no estado ao vivo dela; `Clear` apaga depois da troca feita.
    fn show_problem<'a>(&'a self,name:&'a str,problem:LimitProblem) -> BoxFuture<'a,()>;
    fn diary(&self,name:&str,code:&str,reason:&'static str);
    fn now(&self) -> f64;
    /// O recado para continuar, pelo mesmo `/input` do app, depois da reabertura e da fila solta: a vida nova
    /// o recebe como mensagem dela. `Ok(true)`: entregue; `Ok(false)`: na fila dela, esperando a vez.
    fn send_continue<'a>(&'a self,name:&'a str) -> BoxFuture<'a,Result<bool,String>>;
    /// Fecha com Esc o menu do Claude Code ao bater o limite, se ele está na tela. `Ok(true)`: fechou.
    fn dismiss_limit_menu<'a>(&'a self,name:&'a str) -> BoxFuture<'a,Result<bool,String>>;
    /// Uma troca de agente pedida pelo seletor espera esta sessão: ela leva a conversa ao Codex.
    fn handoff_held(&self,name:&str) -> bool;
    /// O turno que parou começou pelo "continue" do próprio Hangar. `None`: a conversa não se leu.
    fn turn_auto_continued<'a>(&'a self,name:&'a str) -> BoxFuture<'a,Option<bool>>;
}

/// O menu "What do you want to do?" do Claude Code ao bater o limite, no rodapé do pane.
pub fn limit_menu_open(screen:&str) -> bool {
    // Só o rodapé: o menu que subiu com a conversa já foi respondido.
    let tail:Vec<&str> = screen.trim_end().lines().rev().take(12).collect();
    tail.iter().any(|line|line.contains("What do you want to do?")) && tail.iter().any(|line|line.contains("Stop and wait for limit to reset"))
}

#[derive(Debug,PartialEq)]
pub enum LimitProblem { NoRoom { resets_at:Option<f64> }, Failed { code:String }, LoginLost { code:String }, Clear }

#[derive(Default)]
struct Switcher {
    spent:Spent,
    /// O último limite tratado por sessão: o mesmo aviso relido não troca de conta duas vezes.
    handled:Mutex<BTreeMap<String,UsageLimit>>,
    /// A última reabertura por login recusado, por sessão: conta e hora.
    retried:Mutex<BTreeMap<String,(String,f64)>>,
    /// O registro de toda continuação automática, o mesmo da agenda das quedas: reabrir e mandar o
    /// "continue" conta nos mesmos tetos. `None` só nos testes que não olham os tetos.
    ledger:Option<Arc<Mutex<Ledger>>>,
}

enum Outcome { Switched { label:String, explicit:bool, cross_harness:bool }, Stayed(&'static str), Failed(String), Busy(String), Capped(Cap) }

/// O que o teto do registro precisa saber do aviso: a origem, a chave e se o turno foi do Hangar.
struct Gate<'a> { source:Source, key:&'a str, auto:bool }

impl Switcher {
    fn first_time(&self,name:&str,limit:&UsageLimit) -> bool {
        self.handled.lock().is_ok_and(|mut handled|handled.insert(name.to_owned(),limit.clone()).as_ref() != Some(limit))
    }

    fn first_retry(&self,name:&str,account:&str,now:f64) -> bool {
        let account = resolved_path(account);
        let Ok(mut retried) = self.retried.lock() else { return false };
        if Self::retried_within(&retried,name,&account,now) { return false; }
        retried.insert(name.to_owned(),(account,now));
        true
    }

    /// Como `first_retry`, sem gastar a tentativa.
    fn retry_open(&self,name:&str,account:&str,now:f64) -> bool {
        let account = resolved_path(account);
        self.retried.lock().is_ok_and(|retried|!Self::retried_within(&retried,name,&account,now))
    }

    fn retried_within(retried:&BTreeMap<String,(String,f64)>,name:&str,account:&str,now:f64) -> bool {
        retried.get(name).is_some_and(|(last,at)|last == account && now - *at < LOGIN_RETRY_WINDOW_S)
    }

    async fn switch(&self,host:&dyn Host,hit:&LimitHit,gate:&Gate<'_>) -> Outcome {
        let Some(hit_harness) = hangar_limit_switch::Harness::parse(&hit.provider) else {
            return Outcome::Stayed("limit_switch_not_supported");
        };
        let config = host.config().await;
        let spec = match host.spec(&hit.name).await {
            None=>return Outcome::Stayed("limit_switch_not_rust"),
            Some(Err(code))=>return Outcome::Failed(code),
            Some(Ok(spec))=>spec,
        };
        if matches!(spec.account,Account::Engine{..}) { return Outcome::Stayed("limit_switch_engine"); }
        if harness_of_provider(spec.provider) != Some(hit_harness) {
            return Outcome::Stayed("limit_switch_stale");
        }
        let now = host.now();
        let current_id = spent_key(&host.spec_credential_id(&hit.name, &spec).await);
        // Aviso de uma vida que já trocou de conta (o `/conta` passou na frente): a conta de agora não bateu nada.
        if hit.account.is_some() || hit_harness == hangar_limit_switch::Harness::Claude {
            let hit_id = spent_key(&host.hit_credential_id(&hit.provider, hit.account.as_deref()).await);
            if hit_id != current_id {
                return Outcome::Stayed("limit_switch_stale");
            }
        }
        let reset = hit.limit.resets_at.filter(|reset|*reset > now).unwrap_or(now + UNKNOWN_RESET_S);
        // A conta fica gasta para as outras sessões, mas trocar agora levaria a fila que a troca de agente
        // pedida pelo seletor segurou.
        if host.handoff_held(&hit.name) {
            self.spent.mark_limit(&current_id,reset,now,&hit.limit.window);
            return Outcome::Stayed("limit_switch_handoff");
        }
        // A conta que bateu o limite fica gasta para as outras sessões mesmo barrada; a sessão fica onde está.
        self.spent.mark_limit(&current_id,reset,now,&hit.limit.window);
        // A bancada mede um competidor numa conta: trocar de conta ou de agente mudaria o que se mede.
        if spec.bench_env.is_some() { return Outcome::Stayed(BENCH_STAYS); }
        let Some(config) = config else { return Outcome::Stayed("limit_switch_config_unreadable"); };
        if !config.enabled {
            return Outcome::Stayed("limit_switch_disabled");
        }
        if let Some(cap) = self.capped(host,&hit.name,gate) { return Outcome::Capped(cap); }
        self.move_away(host,&hit.name,&spec,hit_harness,&current_id,&config).await
    }

    /// Leva a sessão à conta disponível de mais folga (mesmo harness primeiro; depois na ordem configurada).
    async fn move_away(
        &self,
        host: &dyn Host,
        name: &str,
        spec: &SessionSpec,
        current_harness: hangar_limit_switch::Harness,
        current_id: &str,
        config: &hangar_limit_switch::LimitSwitchConfig,
    ) -> Outcome {
        let mut normalized_config = config.clone();
        normalized_config.disabled_accounts = config.disabled_accounts.iter().map(|id| spent_key(id)).collect();
        let accounts = match host.accounts().await {
            Ok(accounts) => accounts,
            Err(code) => return Outcome::Failed(code),
        };
        let mut quotas = match host.quotas().await { Ok(quotas)=>quotas, Err(code)=>return Outcome::Failed(code) };
        let build_candidates = |accounts: &[AccountEntry], quotas: &[Value], now: f64| -> Vec<hangar_limit_switch::Candidate> {
            accounts
                .iter()
                .map(|acc| {
                    let cred_id = spent_key(&acc.credential_id);
                    let row = quotas.iter().find(|row| {
                        row["id"]
                            .as_str()
                            .map(spent_key)
                            .is_some_and(|id| id == cred_id)
                    });
                    let spent = self.spent.blocks(&cred_id, row, now);
                    let max_pct = row.and_then(quota_max_pct);
                    // Só a conta Claude troca pela folga por hora até o reset (a Pro por último); as outras seguem pelo uso.
                    // A ordem do dono vem antes, em todas.
                    let priority = row.filter(|row| row["estado"] == "lida").and_then(|row| match acc.harness {
                        hangar_limit_switch::Harness::Claude => hangar_quota_priority::claude_row_priority(row, now),
                        _ => max_pct.map(|pct| hangar_quota_priority::Priority::from_usage(pct).pinned_at(hangar_quota_priority::row_pin(row))),
                    });
                    hangar_limit_switch::Candidate {
                        credential_id: cred_id,
                        harness: acc.harness,
                        label: acc.label.clone(),
                        logged_in: acc.logged_in,
                        spent,
                        max_pct,
                        priority,
                    }
                })
                .collect()
        };
        let now_pre = host.now();
        let initial_candidates = build_candidates(&accounts, &quotas, now_pre);
        // Só consulta cota sob demanda do Antigravity quando o harness atual não tem candidata elegível
        // (evita pagar latência de rede em trocas intra-harness como Claude -> Claude).
        let same_harness_has_candidate = initial_candidates.iter().any(|c| {
            c.harness == current_harness
                && c.credential_id != current_id
                && c.logged_in
                && !c.spent
                && !normalized_config.disabled_accounts.iter().any(|d| d == &c.credential_id)
                && c.max_pct.is_some_and(|pct| pct < super::account::FULL_PCT)
        });
        let agy_could_be_target = normalized_config.enabled
            && !same_harness_has_candidate
            && (current_harness == hangar_limit_switch::Harness::Antigravity || normalized_config.allow_cross_harness)
            && initial_candidates.iter().any(|c| {
                c.harness == hangar_limit_switch::Harness::Antigravity
                    && c.logged_in
                    && c.credential_id != current_id
                    && !normalized_config.disabled_accounts.iter().any(|d| d == &c.credential_id)
                    // Marca que a leitura nova libera não veta a própria releitura; depois dela `blocks` vale.
                    && !self.spent.blocks_until_reset(&c.credential_id, now_pre)
            });
        let candidates = if agy_could_be_target {
            host.refresh_antigravity_quota_if_stale().await;
            quotas = match host.quotas().await { Ok(quotas)=>quotas, Err(code)=>return Outcome::Failed(code) };
            // Depois da espera: a leitura gravada nela é a mais nova e não pode parecer futura.
            build_candidates(&accounts, &quotas, host.now())
        } else {
            initial_candidates
        };
        let (target, cross_harness) = match hangar_limit_switch::decide(
            &normalized_config,
            current_harness,
            current_id,
            &candidates,
            super::account::FULL_PCT,
        ) {
            hangar_limit_switch::Decision::Switch { target, cross_harness } => (target, cross_harness),
            hangar_limit_switch::Decision::Stay(code) => {
                if code == "limit_switch_no_room" && crate::warn_limit::allow(Some(name), code) {
                    let (cause, extra) = no_room_candidates(&candidates, current_harness, current_id, &normalized_config);
                    crate::telemetry_hooks::report_health(code, cause, hangar_usage_diary::Severity::Warn, Some(name), extra, None);
                }
                return Outcome::Stayed(code);
            }
        };
        let label = target.label.clone();
        let result = if !cross_harness && current_harness == hangar_limit_switch::Harness::Claude {
            let path = target.credential_id.strip_prefix("claude:").unwrap_or(&target.credential_id).to_owned();
            Self::reopen_when_free(host, name, current_harness, current_id, || host.reopen(name, spec, &path)).await
        } else {
            let (model, effort) = host.harness_defaults(target.harness);
            let cred_id = target.credential_id.clone();
            Self::reopen_when_free(host, name, current_harness, current_id, || {
                host.transfer(name, &cred_id, model.clone(), effort.clone())
            })
            .await
        };
        match result {
            Ok(()) => Outcome::Switched { label, explicit: spec.account_source == AccountSource::Explicit, cross_harness },
            Err(outcome) => outcome,
        }
    }

    /// A fila está segurada, mas a sessão pode estar terminando o turno ou com uma pergunta aberta.
    async fn reopen_when_free<'a>(
        host:&dyn Host,
        name:&str,
        current_harness: hangar_limit_switch::Harness,
        current_id:&str,
        reopen:impl Fn()->BoxFuture<'a,Reopen>,
    ) -> Result<(),Outcome> {
        let mut tries = 0;
        loop {
            // A pessoa pode ter trocado de conta pelo `/conta` nas esperas (catálogos, cotas, sessão ocupada): a
            // escolha dela vence. Sobra só a janela entre esta leitura e a reabertura.
            match host.spec(name).await {
                None=>return Err(Outcome::Stayed("limit_switch_not_rust")),
                Some(Err(code))=>return Err(Outcome::Failed(code)),
                Some(Ok(now_spec)) => {
                    let now_id = spent_key(&host.spec_credential_id(name, &now_spec).await);
                    if harness_of_provider(now_spec.provider) != Some(current_harness) || now_id != current_id {
                        return Err(Outcome::Stayed("limit_switch_stale"));
                    }
                }
            }
            tries += 1;
            match reopen().await {
                Reopen::NotRust=>return Err(Outcome::Stayed("limit_switch_not_rust")),
                Reopen::Failed(code)=>return Err(Outcome::Failed(code)),
                Reopen::Busy(code)=>{
                    host.diary(name,&super::input::diary_code(&format!("limit_switch_busy:{code}")),"troca de conta: a sessão recusou a reabertura por estar ocupada; a troca tenta de novo");
                    if tries >= BUSY_TRIES { return Err(Outcome::Busy(code)); }
                    // Parada no menu do limite, a sessão Claude recusaria até a pessoa responder: o Esc é o Cancelar dele.
                    if current_harness == hangar_limit_switch::Harness::Claude {
                        match host.dismiss_limit_menu(name).await {
                            Ok(true)=>host.diary(name,"limit_switch_menu_dismissed","limite de uso: a troca fechou o menu do limite do Claude Code com Esc"),
                            Ok(false)=>{},
                            Err(code)=>host.diary(name,&super::input::diary_code(&format!("limit_switch_menu_failed:{code}")),"limite de uso: o menu do limite não fechou"),
                        }
                    }
                    host.pause().await;
                },
                Reopen::Done=>return Ok(()),
            }
        }
    }

    /// `None`: reabriu na mesma conta. Reabrir só resolve token velho na memória com um bom no disco: login
    /// apagado vai direto para outra conta.
    async fn recover_login(&self,host:&dyn Host,hit:&AuthHit,gate:&Gate<'_>) -> Option<Outcome> {
        let spec = match host.spec(&hit.name).await {
            None=>return Some(Outcome::Stayed("limit_switch_not_rust")),
            Some(Err(code))=>return Some(Outcome::Failed(code)),
            Some(Ok(spec))=>spec,
        };
        if matches!(spec.account,Account::Engine{..}) { return Some(Outcome::Stayed("limit_switch_engine")); }
        let Some(current_harness) = harness_of_provider(spec.provider) else {
            return Some(Outcome::Stayed("limit_switch_not_supported"));
        };
        let now = host.now();
        let current = host.account_dir(spec.account.config_dir());
        let current_id = spent_key(&host.spec_credential_id(&hit.name, &spec).await);
        let hit_id = spent_key(&host.hit_credential_id(current_harness.as_str(), hit.account.as_deref()).await);
        if hit_id != current_id { return Some(Outcome::Stayed("limit_switch_stale")); }
        // Na bancada nem a reabertura na mesma conta: ela manda um "continue" que a execução medida não pediu.
        if spec.bench_env.is_some() {
            self.mark_refused(hit,&current_id,now);
            return Some(Outcome::Stayed(BENCH_STAYS));
        }
        // Reabrir no Claude levaria a fila que a troca de agente segurou para outro destino. A conta fica gasta para as outras
        // sessões, salvo token velho na memória com login bom no disco, que a reabertura resolveria.
        if host.handoff_held(&hit.name) {
            let recoverable = login_refusal(&hit.code) && host.logged_in(&current)
                && self.retry_open(&hit.name,&current,now);
            if !recoverable { self.mark_refused(hit,&current_id,now); }
            return Some(Outcome::Stayed("limit_switch_handoff"));
        }
        // Antes de gastar a tentativa, recarregar, marcar a conta ou mudar de conta.
        if let Some(cap) = self.capped(host,&hit.name,gate) { return Some(Outcome::Capped(cap)); }
        if host.logged_in(&current) && self.first_retry(&hit.name,&current,now) {
            match Self::reopen_when_free(host,&hit.name,current_harness,&current_id,||host.reload(&hit.name)).await {
                Ok(())=>return None,
                Err(Outcome::Failed(code))=>host.diary(&hit.name,&super::input::diary_code(&format!("login_reload_failed:{code}")),"login recusado: a reabertura na mesma conta falhou; a sessão muda de conta"),
                Err(outcome)=>return Some(outcome),
            }
        }
        self.mark_refused(hit,&current_id,now);
        let Some(mut config) = host.config().await else { return Some(Outcome::Stayed("limit_switch_config_unreadable")); };
        // O /login resolve a recusa: outro agente levaria a conversa para longe da original.
        config.allow_cross_harness = false;
        Some(self.move_away(host,&hit.name,&spec,current_harness,&current_id,&config).await)
    }

    fn mark_refused(&self,hit:&AuthHit,current:&str,now:f64) {
        // Conta suspensa ou fora da organização não volta com login refeito nem com token renovado.
        if login_refusal(&hit.code) {
            self.spent.mark_login(current,now + LOGIN_SPENT_S,now);
        } else {
            self.spent.mark(current,now + LOGIN_SPENT_S,now);
        }
    }

    /// O recado para continuar; `Some` com o código quando ele não saiu.
    async fn tell_to_continue(host:&dyn Host,name:&str) -> Option<String> {
        let report = |code:&str,reason:&'static str|host.diary(name,&super::input::diary_code(code),reason);
        // Depois da fila solta: retida, a vida nova não entregaria nada.
        match host.send_continue(name).await {
            Ok(true) => report("limit_switch_continue_delivered","troca de conta: a vida nova recebeu o recado para continuar"),
            Ok(false) => report("limit_switch_continue_pending","troca de conta: o recado para continuar está na fila da vida nova, esperando a vez"),
            Err(code) => {
                tracing::warn!(session=%name,%code,"troca de conta: o recado para continuar não foi enviado");
                let code = format!("limit_switch_continue_failed:{code}");
                report(&code,"troca de conta: o recado para continuar não foi enviado à vida nova");
                return Some(code);
            }
        }
        None
    }

    /// O recado para continuar e, saindo, a marca no registro: só a continuação feita entra nos tetos.
    async fn continue_counted(&self,host:&dyn Host,name:&str,source:Source,key:&str) -> Option<String> {
        let failed = Self::tell_to_continue(host,name).await;
        if failed.is_none() && let Some(ledger) = &self.ledger {
            ledger.lock().unwrap_or_else(std::sync::PoisonError::into_inner).record(name,source,key,StopKind::Other,host.now());
        }
        failed
    }

    /// Lê quem começou o turno parado. A mensagem da pessoa zera a corrente: o teto segura o laço do Hangar
    /// consigo mesmo, nunca o pedido dela.
    async fn gate<'a>(&self,host:&dyn Host,name:&str,source:Source,key:&'a str) -> Gate<'a> {
        let Some(ledger) = &self.ledger else { return Gate { source,key,auto:false } };
        // A conversa que não se lê conta como do Hangar: o laço é o pior caso.
        let auto = host.turn_auto_continued(name).await.unwrap_or(true);
        if !auto { ledger.lock().unwrap_or_else(std::sync::PoisonError::into_inner).person_wrote(name); }
        Gate { source,key,auto }
    }

    /// O teto do registro, conferido antes de reabrir: barrada, nada reabre e a sessão não muda de conta. No
    /// login recusado nenhuma conta fica gasta; no limite, a que bateu fica.
    fn capped(&self,host:&dyn Host,name:&str,gate:&Gate<'_>) -> Option<Cap> {
        if !gate.auto { return None; }
        let ledger = self.ledger.as_ref()?;
        ledger.lock().unwrap_or_else(std::sync::PoisonError::into_inner).allow(name,gate.source,gate.key,StopKind::Other,host.now()).err()
    }

    fn report_capped(host:&dyn Host,name:&str,cap:Cap) {
        tracing::warn!(session=%name,cap=cap.code(),"continuação automática barrada pelo teto do registro; a sessão não reabre");
        host.diary(name,&format!("auto_continue_capped:{}",cap.code()),"continuar sozinho: um teto do registro barrou a reabertura");
    }

    async fn handle_auth(&self,host:&dyn Host,hit:AuthHit) {
        // Cada recusa tem a sua chave: quem segura a recusa repetida é a corrente, não a chave.
        let key = format!("login:{}:{}",hit.account.as_deref().unwrap_or_default(),host.now());
        let gate = self.gate(host,&hit.name,Source::LoginRetry,&key).await;
        let outcome = self.recover_login(host,&hit,&gate).await;
        host.release(&hit.name).await;
        let report = |code:&str,reason:&'static str|host.diary(&hit.name,&super::input::diary_code(code),reason);
        let continued = match &outcome {
            None=>{
                report("login_reopened","login recusado: a sessão reabriu na mesma conta para reler o login");
                Some(self.continue_counted(host,&hit.name,Source::LoginRetry,&key).await)
            }
            Some(Outcome::Switched { label,explicit,.. })=>{
                tracing::info!(session=%hit.name,code=%hit.code,to=%label,explicit,"login recusado: sessão reaberta em outra conta");
                report("login_switched","login recusado: a sessão reabriu na conta logada de mais folga");
                if *explicit { report("explicit_account","login recusado: a conta escolhida pela pessoa foi trocada"); }
                Some(self.continue_counted(host,&hit.name,Source::LoginRetry,&key).await)
            }
            Some(Outcome::Capped(cap))=>{ Self::report_capped(host,&hit.name,*cap); None }
            Some(Outcome::Stayed(code))=>{ report(code,"login recusado: a sessão não mudou de conta"); None }
            Some(Outcome::Failed(code) | Outcome::Busy(code))=>{
                tracing::warn!(session=%hit.name,%code,"login recusado: a troca de conta falhou");
                report(code,"login recusado: a troca de conta falhou; a sessão fica parada");
                None
            }
        };
        let problem = match (continued,&outcome) {
            (Some(failed),_)=>Some(failed.map_or(LimitProblem::Clear,|code|LimitProblem::LoginLost { code })),
            (None,Some(Outcome::Capped(cap)))=>Some(LimitProblem::Failed { code:capped_detail(*cap) }),
            (None,Some(Outcome::Stayed(code @ ("limit_switch_no_room" | "limit_switch_disabled" | "limit_switch_config_unreadable" | BENCH_STAYS))))=>Some(LimitProblem::LoginLost { code:(*code).to_owned() }),
            (None,Some(Outcome::Failed(code) | Outcome::Busy(code)))=>Some(LimitProblem::LoginLost { code:code.clone() }),
            (None,_)=>None,
        };
        if let Some(problem) = problem { host.show_problem(&hit.name,problem).await; }
    }

    async fn handle(&self,host:&dyn Host,hit:LimitHit) {
        let first = self.first_time(&hit.name,&hit.limit);
        let key = limit_key(&hit,host.now());
        let outcome = if first {
            let gate = self.gate(host,&hit.name,Source::LimitSwitch,&key).await;
            Some(self.switch(host,&hit,&gate).await)
        } else { None };
        // Todo aviso segura a fila, inclusive o repetido: qualquer fim a solta.
        host.release(&hit.name).await;
        let Some(outcome) = outcome else {
            host.diary(&hit.name,"limit_switch_repeated","limite de uso: o mesmo aviso já tratado chegou de novo e não troca outra vez");
            return;
        };
        let report = |code:&str,reason:&'static str|host.diary(&hit.name,&super::input::diary_code(code),reason);
        // O recado que não saiu: a sessão segue parada no aviso, e a linha mostra isso em vez de limpar.
        let mut continue_failed:Option<String> = None;
        // Só o aviso que não pede troca fica guardado. Na conta nova o limite é outro (mesmo com o mesmo reset
        // arredondado); a troca que falhou, sem folga ou ocupada tenta de novo no próximo turno parado, e o aviso
        // velho relido é barrado pela conta gasta e pelo `limit_switch_stale`.
        // A conta trocada pela pessoa no meio da espera também esquece: o limite dela é outro.
        if !matches!(outcome,Outcome::Stayed(code) if !matches!(code,"limit_switch_no_room" | "limit_switch_stale" | "limit_switch_handoff" | "limit_switch_disabled" | "limit_switch_config_unreadable"))
            && let Ok(mut handled) = self.handled.lock() {
            handled.remove(&hit.name);
        }
        match &outcome {
            // Barrado, o aviso sai da memória: depois de uma resposta ou de uma mensagem da pessoa, relido, tenta de novo.
            Outcome::Capped(cap) => Self::report_capped(host,&hit.name,*cap),
            Outcome::Switched { label,explicit,cross_harness } => {
                tracing::info!(session=%hit.name,window=%hit.limit.window,to=%label,explicit,cross_harness,"limite de uso: sessão reaberta em outra conta");
                if *cross_harness { report("transferred","limite de uso: a conversa foi transferida para outro agente com folga"); }
                else { report("switched","limite de uso: a sessão reabriu na conta de mais folga"); }
                // O limite vence a conta escolhida pela pessoa, e isso fica registrado.
                if *explicit { report("explicit_account","limite de uso: a conta escolhida pela pessoa foi trocada"); }
                continue_failed = self.continue_counted(host,&hit.name,Source::LimitSwitch,&key).await;
            }
            Outcome::Stayed("limit_switch_no_room") => {
                tracing::warn!(session=%hit.name,window=%hit.limit.window,"limite de uso: nenhuma conta com folga; a sessão fica parada");
                report("limit_switch_no_room","limite de uso: nenhuma conta com folga; a sessão fica parada até o reset");
            }
            Outcome::Stayed(code @ "limit_switch_not_rust") => {
                tracing::warn!(session=%hit.name,code,"limite de uso: a sessão saiu do Rust antes da troca");
                report(code,"limite de uso: a sessão fechou ou mudou de nome antes da troca de conta");
            }
            Outcome::Stayed(code) => {
                tracing::info!(session=%hit.name,code,"limite de uso sem troca de conta");
                report(code,"limite de uso: a sessão não troca de conta por este motivo");
            }
            Outcome::Failed(code) => {
                tracing::warn!(session=%hit.name,%code,"limite de uso: a troca de conta falhou");
                report(&code,"limite de uso: a troca de conta falhou; a sessão fica parada");
            }
            Outcome::Busy(code) => {
                tracing::warn!(session=%hit.name,%code,"limite de uso: a sessão seguiu ocupada; a troca fica para o próximo aviso");
                report(&code,"limite de uso: a sessão seguiu ocupada e a troca de conta não aconteceu");
            }
        }
        let problem = match &outcome {
            Outcome::Switched { .. }=>Some(continue_failed.map_or(LimitProblem::Clear,|code|LimitProblem::Failed { code })),
            Outcome::Stayed("limit_switch_no_room")=>Some(LimitProblem::NoRoom { resets_at:hit.limit.resets_at }),
            Outcome::Failed(code) | Outcome::Busy(code)=>Some(LimitProblem::Failed { code:code.clone() }),
            Outcome::Capped(cap)=>Some(LimitProblem::Failed { code:capped_detail(*cap) }),
            Outcome::Stayed(_)=>None,
        };
        if let Some(problem) = problem { host.show_problem(&hit.name,problem).await; }
    }
}

/// O vigia que recebe do runtime as sessões paradas no limite, uma troca por vez: duas sessões batendo o
/// limite juntas não escolhem a mesma conta sem ver a outra gasta.
pub fn spawn(st:Arc<AppState>) -> Option<tokio::task::JoinHandle<()>> {
    let runtime = st.state.runtime.get()?.clone();
    let ledger = st.auto_continue.get().map(|auto|auto.ledger.clone());
    let (sink,mut hits) = tokio::sync::mpsc::unbounded_channel();
    runtime.set_limit_sink(sink);
    let (sink,mut refusals) = tokio::sync::mpsc::unbounded_channel();
    runtime.set_auth_sink(sink);
    let switcher = Switcher { spent:Spent::at(st.accounts.quota_path().with_file_name("limit-spent.json")),ledger,..Switcher::default() };
    let host = Native { st,runtime };
    Some(tokio::spawn(async move {
        loop {
            tokio::select! {
                Some(hit) = hits.recv() => switcher.handle(&host,hit).await,
                Some(hit) = refusals.recv() => switcher.handle_auth(&host,hit).await,
                else => break,
            }
        }
    }))
}

struct Native { st:Arc<AppState>, runtime:Arc<RuntimeRegistry> }

fn reopen_result(outcome:Option<Result<crate::runtime::claude_reopen::Reopened,crate::runtime::claude_reopen::ReopenFailure>>) -> Reopen {
    match outcome {
        None=>Reopen::NotRust,
        Some(Err(failure)) if !failure.stopped && (super::busy_refusal(&failure.error).is_some() || failure.error.code=="lifecycle_busy") => Reopen::Busy(failure.error.code),
        Some(Err(failure))=>Reopen::Failed(failure.error.code),
        Some(Ok(_))=>Reopen::Done,
    }
}

fn transfer_result(outcome: Result<Value, hangar_conversation_transfer::TransferError>) -> Reopen {
    match outcome {
        Ok(_) => Reopen::Done,
        Err(error) if crate::runtime::claude_reopen::transfer::waits(&error.code) => Reopen::Busy(error.code),
        Err(error) => Reopen::Failed(error.code),
    }
}

pub(crate) fn kimi_provider_for_alias(table: &toml::Table, alias: &str) -> Option<String> {
    table
        .get("models")
        .and_then(toml::Value::as_table)
        .and_then(|models| models.get(alias))
        .and_then(toml::Value::as_table)
        .and_then(|entry| entry.get("provider"))
        .and_then(toml::Value::as_str)
        .filter(|provider| !provider.is_empty())
        .map(|provider| format!("kimi:{provider}"))
}

/// O alias que leva o Kimi ao provedor `credential_id`: o padrão salvo, se for dele; senão o `default_model` ou o
/// primeiro alias do provedor. `None`: nenhum alias usa esse provedor.
pub(crate) fn kimi_alias_for(
    env: &crate::accounts::environment::AccountEnvironment,
    credential_id: &str,
    saved: Option<&str>,
) -> Option<String> {
    let cfg = crate::accounts::quotas::other::load(env);
    let table = cfg.kimi_text.as_deref().and_then(|text| text.parse::<toml::Table>().ok())?;
    let of_provider = |alias: &str| kimi_provider_for_alias(&table, alias).as_deref() == Some(credential_id);
    let default = table.get("default_model").and_then(toml::Value::as_str);
    [saved, default]
        .into_iter()
        .flatten()
        .find(|alias| of_provider(*alias))
        .map(str::to_owned)
        .or_else(|| {
            table
                .get("models")
                .and_then(toml::Value::as_table)?
                .keys()
                .find(|alias| of_provider(alias.as_str()))
                .cloned()
        })
}

fn default_kimi_credential_id(env: &crate::accounts::environment::AccountEnvironment) -> String {
    resolve_kimi_credential_id(env, None, None)
}

/// Resolve o ID de credencial Kimi da sessão consultando primeiro o alias ativo no `wire.jsonl`,
/// depois `spec.model`, depois `default_model` no `config.toml`, e por fim a primeira fonte configurada.
fn resolve_kimi_credential_id(
    env: &crate::accounts::environment::AccountEnvironment,
    spec_model: Option<&str>,
    wire_path: Option<&std::path::Path>,
) -> String {
    let cfg = crate::accounts::quotas::other::load(env);
    let table = cfg.kimi_text.as_deref().and_then(|text| text.parse::<toml::Table>().ok());
    let wire_alias = wire_path.and_then(|path| {
        let mut tail = crate::runtime::other_terminal::kimi_status::WireTail::default();
        tail.read(path).ok().and_then(|facts| facts.alias.clone())
    });
    if let Some(table) = table.as_ref() {
        let model_alias = spec_model.map(str::trim).filter(|m| !m.is_empty());
        let default_alias = table.get("default_model").and_then(toml::Value::as_str);
        for alias in [wire_alias.as_deref(), model_alias, default_alias].into_iter().flatten() {
            if let Some(candidate) = kimi_provider_for_alias(table, alias) {
                return candidate;
            }
        }
    }
    cfg.sources
        .iter()
        .find(|source| source.provider == "kimi" && source.id.starts_with("kimi:"))
        .map_or_else(|| "kimi:managed:kimi-code".into(), |source| source.id.clone())
}

/// Normaliza os defaults de `session-defaults.json` para a transferência: `effort == "off"` vira `None`
/// (evitando rejeição por `Request::valid()`) e `Harness::Kimi` sempre omite `effort`.
fn normalize_harness_defaults(
    harness: hangar_limit_switch::Harness,
    model: String,
    effort: String,
) -> (Option<String>, Option<String>) {
    let model = (!model.trim().is_empty()).then_some(model);
    let effort = if harness == hangar_limit_switch::Harness::Kimi {
        None
    } else {
        let trimmed = effort.trim();
        (!trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("off")).then_some(effort)
    };
    (model, effort)
}

/// Se a transferência falhar com `session_transfer_invalid_model_choice` ao usar um padrão salvo
/// (`model` ou `effort` obsoleto em `session-defaults.json`), tenta uma vez com `(None, None)`.
async fn transfer_with_fallback<F, Fut>(
    model: Option<String>,
    effort: Option<String>,
    mut run: F,
) -> Result<Value, hangar_conversation_transfer::TransferError>
where
    F: FnMut(Option<String>, Option<String>) -> Fut,
    Fut: std::future::Future<Output = Result<Value, hangar_conversation_transfer::TransferError>>,
{
    let had_choice = model.is_some() || effort.is_some();
    match run(model, effort).await {
        Err(err) if had_choice && err.code == "session_transfer_invalid_model_choice" => {
            run(None, None).await
        }
        other => other,
    }
}

impl Host for Native {
    fn config(&self) -> BoxFuture<'_, Option<hangar_limit_switch::LimitSwitchConfig>> {
        Box::pin(async move {
            let home = self.st.accounts.env.home.clone();
            // Só o arquivo ausente vale o padrão (`Store::load`); o ilegível pode ser uma troca desligada.
            match tokio::task::spawn_blocking(move || hangar_limit_switch::Store::for_home(&home).load()).await {
                Ok(Ok(config)) => Some(config),
                Ok(Err(error)) => {
                    tracing::warn!(
                        code = "limit_switch_config_unreadable",
                        error = &error as &dyn std::error::Error,
                        "configuração da troca automática ilegível no vigia; nenhuma troca até ela voltar a se ler"
                    );
                    None
                }
                Err(error) => {
                    tracing::warn!(
                        code = "limit_switch_config_unreadable",
                        error = &error as &dyn std::error::Error,
                        "leitura da configuração da troca automática interrompida no vigia; nenhuma troca"
                    );
                    None
                }
            }
        })
    }
    fn dismiss_limit_menu<'a>(&'a self,name:&'a str) -> BoxFuture<'a,Result<bool,String>> {
        Box::pin(async move { self.runtime.dismiss_claude_limit_menu(name).await.map_err(|error|error.code) })
    }
    fn spec<'a>(&'a self,name:&'a str) -> BoxFuture<'a,Option<Result<SessionSpec,String>>> {
        Box::pin(async move { self.runtime.session_spec_for_transfer(name).await.map(|spec|spec.map_err(|error|error.code)) })
    }
    fn account_dir(&self,config_dir:Option<&str>) -> String {
        config_dir.map_or_else(||self.runtime.codex_environment().claude_base.to_string_lossy().into_owned(),str::to_owned)
    }
    fn spec_credential_id<'a>(&'a self, name: &'a str, spec: &'a SessionSpec) -> BoxFuture<'a, String> {
        Box::pin(async move {
            let env = self.st.accounts.env.clone();
            match (&spec.provider, &spec.account) {
                (AgentProvider::Claude, _) => {
                    format!("claude:{}", resolved_path(&self.account_dir(spec.account.config_dir())))
                }
                (AgentProvider::Antigravity, account) => {
                    let dir = crate::session_open::agents::agy_account(account).gemini_dir(&env.home);
                    format!("antigravity:{}", resolved_path(&dir.to_string_lossy()))
                }
                (AgentProvider::Codex, account) => {
                    let wanted_id = match account {
                        Account::Codex { account_id } if !account_id.is_empty() => account_id.as_str(),
                        _ => "default",
                    };
                    let home = self
                        .st
                        .accounts
                        .visible_codex_accounts()
                        .ok()
                        .and_then(|list| list.into_iter().find(|a| a.id == wanted_id).map(|a| a.home))
                        .unwrap_or_else(|| env.codex_default.clone());
                    format!("codex:{}", resolved_path(&home.to_string_lossy()))
                }
                (AgentProvider::Kimi, _) => {
                    let wire_path = self
                        .runtime
                        .other_info(name)
                        .await
                        .and_then(|info| info.jsonl)
                        .filter(|p| !p.as_os_str().is_empty());
                    let spec_model = spec.model.clone();
                    tokio::task::spawn_blocking(move || {
                        resolve_kimi_credential_id(&env, spec_model.as_deref(), wire_path.as_deref())
                    })
                    .await
                    .unwrap_or_else(|_| "kimi:managed:kimi-code".into())
                }
                _ => format!("claude:{}", resolved_path(&self.account_dir(spec.account.config_dir()))),
            }
        })
    }
    fn hit_credential_id<'a>(&'a self, provider: &'a str, account: Option<&'a str>) -> BoxFuture<'a, String> {
        Box::pin(async move {
            if let Some(acc) = account
                && (acc.starts_with("claude:")
                    || acc.starts_with("codex:")
                    || acc.starts_with("antigravity:")
                    || acc.starts_with("kimi:"))
            {
                return spent_key(acc);
            }
            let env = self.st.accounts.env.clone();
            match provider {
                "claude" => format!("claude:{}", resolved_path(&self.account_dir(account))),
                "antigravity" => {
                    let dir = account
                        .map(std::path::PathBuf::from)
                        .unwrap_or_else(|| hangar_antigravity::Account::default().gemini_dir(&env.home));
                    format!("antigravity:{}", resolved_path(&dir.to_string_lossy()))
                }
                "codex" => {
                    let home = match account {
                        Some(acc) if std::path::Path::new(acc).is_absolute() => std::path::PathBuf::from(acc),
                        Some(id) => self
                            .st
                            .accounts
                            .visible_codex_accounts()
                            .ok()
                            .and_then(|list| list.into_iter().find(|a| a.id == id).map(|a| a.home))
                            .unwrap_or_else(|| env.codex_default.clone()),
                        None => env.codex_default.clone(),
                    };
                    format!("codex:{}", resolved_path(&home.to_string_lossy()))
                }
                "kimi" => match account {
                    Some(provider_name) => format!("kimi:{provider_name}"),
                    None => tokio::task::spawn_blocking(move || default_kimi_credential_id(&env))
                        .await
                        .unwrap_or_else(|_| "kimi:managed:kimi-code".into()),
                },
                _ => spent_key(account.unwrap_or_default()),
            }
        })
    }
    fn accounts(&self) -> BoxFuture<'_, Result<Vec<AccountEntry>, String>> {
        Box::pin(async move {
            use hangar_limit_switch::Harness;
            let mut out = Vec::new();
            let env = self.st.accounts.env.clone();

            // 1. Contas Claude. Sem a lista, a troca falha: seguir sem elas mandaria a sessão a outro agente
            // com conta Claude de folga.
            let catalog = self.st.accounts.claude_catalog().map_err(|error| error.code.to_string())?;
            {
                for row in catalog.as_array().into_iter().flatten() {
                    let Some(path) = row["path"].as_str() else { continue };
                    let label = row["label"].as_str().unwrap_or(path).to_owned();
                    let logged_in = self.logged_in(path);
                    out.push(AccountEntry {
                        credential_id: format!("claude:{}", resolved_path(path)),
                        harness: Harness::Claude,
                        label,
                        logged_in,
                    });
                }
            }

            // 2. Contas Antigravity
            let agy_env = env.clone();
            let agy_accounts = tokio::task::spawn_blocking(move || {
                hangar_antigravity::paths::known_accounts(&agy_env.home)
                    .into_iter()
                    // O `agy` só usa a conta padrão: conta extra seria recusada na transferência.
                    .filter(|account| account.is_default() && account.data_dir(&agy_env.home).is_dir())
                    .map(|account| {
                        let dir = account.gemini_dir(&agy_env.home);
                        let logged_in = crate::accounts::antigravity::probe_signed(&agy_env, &account) == Some(true);
                        AccountEntry {
                            credential_id: format!("antigravity:{}", resolved_path(&dir.to_string_lossy())),
                            harness: Harness::Antigravity,
                            label: crate::accounts::antigravity::label(&account),
                            logged_in,
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default();
            out.extend(agy_accounts);

            // 3. Contas Codex
            if let Ok(codex_list) = self.st.accounts.visible_codex_accounts() {
                let deadline = self.st.accounts.codex_auth_deadline;
                let checks = futures_util::future::join_all(codex_list.iter().map(|account| {
                    let service = self.st.accounts.clone();
                    let acc = account.clone();
                    async move {
                        let auth = tokio::time::timeout(deadline, service.read_codex_auth_fast(&acc))
                            .await
                            .ok();
                        let logged_in = auth.is_some_and(|a| a["status"] == "connected");
                        AccountEntry {
                            credential_id: format!("codex:{}", resolved_path(&acc.home.to_string_lossy())),
                            harness: Harness::Codex,
                            label: acc.id.clone(),
                            logged_in,
                        }
                    }
                }))
                .await;
                out.extend(checks);
            }

            // 4. Contas Kimi
            let kimi_env = env.clone();
            let kimi_accounts = tokio::task::spawn_blocking(move || {
                let installed = crate::runtime::process::resolve_program("kimi", &kimi_env.base).is_some();
                let cfg = crate::accounts::quotas::other::load(&kimi_env);
                cfg.sources
                    .into_iter()
                    .filter(|source| source.id.starts_with("kimi:"))
                    .map(|source| {
                        let suffix = source.id.split_once(':').map_or("", |(_, tail)| tail);
                        let label = source
                            .label
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(suffix)
                            .to_owned();
                        AccountEntry {
                            credential_id: source.id,
                            harness: Harness::Kimi,
                            label,
                            logged_in: installed,
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default();
            out.extend(kimi_accounts);

            Ok(out)
        })
    }
    fn refresh_antigravity_quota_if_stale(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            // Só a conta padrão entra na troca: as outras não precisam de leitura nova.
            let account = hangar_antigravity::Account::default();
            if hangar_antigravity::usage::stale(&account.quota_path(&self.st.accounts.env.home), self.now()) {
                self.st.accounts.refresh_agy_accounts(false, vec![account]).await;
            }
        })
    }
    fn quotas(&self) -> BoxFuture<'_,Result<Vec<Value>,String>> {
        Box::pin(async move {
            let quotas = self.st.accounts.quotas(None,false,true).await.map_err(|error|error.code.to_string())?;
            Ok(quotas
                .as_array()
                .into_iter()
                .flatten()
                .filter(|row| matches!(row["provedor"].as_str(), Some("claude" | "antigravity" | "codex" | "kimi")))
                .cloned()
                .collect())
        })
    }
    fn harness_defaults(&self, harness: hangar_limit_switch::Harness) -> (Option<String>, Option<String>) {
        match crate::session_defaults::saved(&self.st.accounts.env.home, harness.as_str(), "", "") {
            Ok(Some(defaults)) => normalize_harness_defaults(harness, defaults.model, defaults.effort),
            _ => (None, None),
        }
    }
    fn reopen<'a>(&'a self,name:&'a str,spec:&'a SessionSpec,path:&'a str) -> BoxFuture<'a,Reopen> {
        Box::pin(async move { reopen_result(super::account::reopen_in(&self.st,&self.runtime,name,spec,path,false,ChangeReason::LimitSwitch).await) })
    }
    fn transfer<'a>(&'a self, name: &'a str, credential_id: &'a str, model: Option<String>, effort: Option<String>) -> BoxFuture<'a, Reopen> {
        Box::pin(async move {
            // No Kimi a conta é o provedor do alias: sem um alias dele, a sessão reabriria no provedor esgotado.
            let model = if credential_id.starts_with("kimi:") {
                let (env, cred, saved) = (self.st.accounts.env.clone(), credential_id.to_owned(), model);
                match tokio::task::spawn_blocking(move || kimi_alias_for(&env, &cred, saved.as_deref())).await {
                    Ok(Some(alias)) => Some(alias),
                    _ => return Reopen::Failed("session_transfer_unknown_account".into()),
                }
            } else {
                model
            };
            let outcome = super::relaunch::during_life_change(
                &self.st,
                name,
                transfer_with_fallback(model, effort, |m, e| {
                    self.runtime.transfer_for_limit_switch(
                        name,
                        credential_id.to_owned(),
                        m,
                        e,
                        self.st.accounts.clone(),
                        self.st.dictation_models.clone(),
                    )
                }),
            )
            .await;
            self.st.list.invalidate();
            transfer_result(outcome)
        })
    }
    fn reload<'a>(&'a self,name:&'a str) -> BoxFuture<'a,Reopen> {
        Box::pin(async move {
            let change = SessionChange { reason:ChangeReason::Reload,surface:None,account:None,permission_mode:None,model:None,effort:None,service_tier:None };
            let (runtime,owned) = (self.runtime.clone(),name.to_owned());
            reopen_result(super::relaunch::reopen_detached(&self.st,name,async move { runtime.reopen_claude_session(&owned,change,None).await }).await)
        })
    }
    fn logged_in(&self,path:&str) -> bool { crate::accounts::claude_refresh::has_login(std::path::Path::new(path)) }
    // A mudança de máquina também segura: trocar de conta aqui reviveria a sessão que pode estar viva lá.
    fn handoff_held(&self,name:&str) -> bool { self.runtime.handoff_held(name) || self.runtime.moving_away(name).is_some() }
    fn turn_auto_continued<'a>(&'a self,name:&'a str) -> BoxFuture<'a,Option<bool>> {
        Box::pin(async move {
            let spec_provider = self
                .runtime
                .session_spec_for_transfer(name)
                .await
                .and_then(Result::ok)
                .and_then(|spec| transcript_provider_of(spec.provider));
            let row = self.st.list.last_rows().and_then(|rows| rows.iter().find(|row| row.name == name).cloned());
            let provider = spec_provider
                .or_else(|| row.as_ref().and_then(|r| crate::transcript::Provider::parse(&r.provider)))
                .unwrap_or(crate::transcript::Provider::Claude);
            let transcript = if provider == crate::transcript::Provider::Claude {
                match self.runtime.context_transcript(name).await {
                    Ok((_, transcript)) => transcript,
                    Err(_) => row
                        .as_ref()?
                        .jsonl
                        .as_deref()
                        .filter(|jsonl| !jsonl.is_empty())
                        .map(std::path::PathBuf::from)?,
                }
            } else {
                let from_row = row
                    .as_ref()
                    .and_then(|r| r.jsonl.as_deref())
                    .filter(|jsonl| !jsonl.is_empty())
                    .map(std::path::PathBuf::from);
                match from_row {
                    Some(path) => path,
                    None => {
                        if let Some(info) = self.runtime.other_info(name).await
                            && let Some(path) = info.jsonl.filter(|p| !p.as_os_str().is_empty())
                        {
                            path
                        } else if let Some(target) = self.runtime.writable(name).await
                            && let Ok(snap) = target.handle.snapshot().await
                            && let Some(path) = snap["view"]["rollout_path"]
                                .as_str()
                                .or_else(|| snap["view"]["transcript"].as_str())
                                .filter(|p| !p.is_empty())
                        {
                            std::path::PathBuf::from(path)
                        } else {
                            return None;
                        }
                    }
                }
            };
            tokio::task::spawn_blocking(move || transcript_turn_auto(provider, &transcript))
                .await
                .ok()
                .flatten()
        })
    }
    fn release<'a>(&'a self,name:&'a str) -> BoxFuture<'a,()> { self.runtime.release_limit(name); Box::pin(async {}) }
    fn pause(&self) -> BoxFuture<'_,()> { Box::pin(tokio::time::sleep(std::time::Duration::from_secs(3))) }
    fn show_problem<'a>(&'a self,name:&'a str,problem:LimitProblem) -> BoxFuture<'a,()> {
        let shown = match problem {
            LimitProblem::NoRoom { resets_at }=>Some(("limit_switch_no_room".to_owned(),
                resets_at.and_then(|at|crate::runtime::local_policy::local_hhmm(at.floor() as i64)).unwrap_or_default())),
            LimitProblem::Failed { code }=>Some(("limit_switch_failed".to_owned(),code)),
            LimitProblem::LoginLost { code }=>Some(("limit_switch_login_lost".to_owned(),code)),
            LimitProblem::Clear=>None,
        };
        Box::pin(self.runtime.show_limit_problem(name,shown))
    }
    fn diary(&self,name:&str,code:&str,reason:&'static str) { self.st.diag.report("session.limit_switch",name,code,reason); }
    fn now(&self) -> f64 { crate::state::monitor::wall_now() }
    fn send_continue<'a>(&'a self,name:&'a str) -> BoxFuture<'a,Result<bool,String>> {
        Box::pin(async move {
            let message = super::message_source::MessageContext::session_automation(&self.st, name);
            let (status,reply) = message.scope(super::input::write_input(&self.st,name,CONTINUE,false)).await;
            if status.is_success() { return Ok(reply["delivered"] == true); }
            Err(reply["detail"]["code"].as_str().unwrap_or("limit_switch_continue_refused").to_owned())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use crate::session_open::{AccountSource,SPEC_VERSION,Surface};

    const FIVE_HOUR:&str = include_str!("../../tests/it/fixtures/usage_limit/claude_five_hour_sdk.jsonl");
    const SEVEN_DAY:&str = include_str!("../../tests/it/fixtures/usage_limit/claude_seven_day_tui.jsonl");
    const OLD_CLI:&str = include_str!("../../tests/it/fixtures/usage_limit/claude_old_cli.jsonl");

    #[test]
    fn the_limit_line_at_the_end_of_the_transcript_gives_window_and_reset() {
        assert_eq!(transcript_limit(FIVE_HOUR,1791570000.0),Some(UsageLimit { window:"five_hour".into(),resets_at:Some(1791577800.0) }));
        assert_eq!(transcript_limit(SEVEN_DAY,1791900000.0),Some(UsageLimit { window:"seven_day".into(),resets_at:Some(1791928800.0) }));
        assert_eq!(transcript_limit(OLD_CLI,1789560000.0),Some(UsageLimit { window:"five_hour".into(),resets_at:Some(1789566600.0) }));
        // O limite semanal do CLI de 10/2026, entre `api-request` e `turn_duration`.
        let weekly = include_str!("../../tests/it/fixtures/usage_limit/claude_weekly_limit_tui_2026_10.jsonl");
        assert_eq!(transcript_limit(weekly,1792249428.0),Some(UsageLimit { window:"seven_day".into(),resets_at:Some(1792270800.0) }));
    }

    /// Sem o reset conhecido cada aviso tem chave própria: o "uma vez por aviso" não barra o limite que volta dias
    /// depois na mesma conta. Com o reset, o mesmo aviso relido é a mesma chave.
    #[test]
    fn a_limit_without_reset_gets_its_own_key() {
        let hit = |resets_at| LimitHit { name:"s".into(),provider:"claude".into(),account:Some("/a".into()),
            limit:UsageLimit { window:"five_hour".into(),resets_at } };
        assert_ne!(limit_key(&hit(None),1000.0),limit_key(&hit(None),200_000.0));
        assert_eq!(limit_key(&hit(Some(5000.0)),1000.0),limit_key(&hit(Some(5000.0)),2000.0));
        assert_ne!(limit_key(&hit(Some(5000.0)),1000.0),limit_key(&hit(Some(6000.0)),1000.0));
    }

    #[test]
    fn bookkeeping_lines_after_the_limit_do_not_hide_it() {
        let tail = format!("{FIVE_HOUR}{}\n{}\n{}\n",
            json!({"type":"last-prompt","lastPrompt":"x","sessionId":"s"}),
            json!({"type":"assistant","isSidechain":true,"message":{"content":[]}}),
            json!({"type":"queue-operation","operation":"enqueue"}));
        assert!(transcript_limit(&tail,1791570000.0).is_some());
    }

    #[test]
    fn a_login_refusal_is_told_apart_from_a_limit_and_from_a_later_message() {
        let refused = json!({"type":"assistant","isSidechain":false,"isApiErrorMessage":true,"error":"authentication_failed",
            "message":{"content":[{"type":"text","text":"Failed to authenticate: OAuth session expired and could not be refreshed"}]}}).to_string();
        assert_eq!(transcript_auth_error(&refused),Some(("authentication_failed".to_owned(),None)));
        assert_eq!(transcript_limit(&refused,1791570000.0),None);
        assert_eq!(transcript_auth_error(FIVE_HOUR),None,"limite não é recusa de login");
        let later = format!("{refused}\n{}\n",json!({"type":"user","isSidechain":false,"message":{"content":"segue"}}));
        assert_eq!(transcript_auth_error(&later),None,"a conversa seguiu depois do erro");
        assert_eq!(auth_error(None,Some(401)).as_deref(),Some("api_401"));
        assert_eq!(auth_error(Some("rate_limit"),Some(429)),None);
    }

    #[test]
    fn a_passed_reset_or_a_later_message_is_not_the_current_limit() {
        assert_eq!(transcript_limit(FIVE_HOUR,1791577801.0),None,"o reset já passou");
        let later = format!("{FIVE_HOUR}{}\n",json!({"type":"user","isSidechain":false,"message":{"content":"segue"}}));
        assert_eq!(transcript_limit(&later,1791570000.0),None,"a conversa seguiu depois do aviso");
        let throttle = json!({"type":"assistant","isSidechain":false,"isApiErrorMessage":true,"error":"rate_limit",
            "message":{"content":[{"type":"text","text":"API Error: rate limited"}]}}).to_string();
        assert_eq!(transcript_limit(&throttle,1791570000.0),None,"aperto temporário não é a cota");
        let mut other:Value = serde_json::from_str(FIVE_HOUR.trim()).unwrap();
        other["apiError"] = json!("overloaded");
        assert_eq!(transcript_limit(&other.to_string(),1791570000.0),None,"a reserva da cota recusada é só do CLI sem apiError");
        assert_eq!(transcript_limit("{\"type\":\"assistant\",\"isSidechain\":false,tor",1791570000.0),None);
    }

    fn spec(account:Account) -> SessionSpec {
        SessionSpec { version:SPEC_VERSION,key:"k".into(),name:"s".into(),cwd:"/w".into(),provider:AgentProvider::Claude,
            surface:Surface::Headless,account,account_source:AccountSource::Default,model:None,effort:None,service_tier:None,
            permission_mode:None,subagent_model:None,customizations:None,jev:false,code_mode:false,read_only:false,worktree:None,creator:None,
            created_at:1.0,conversation:None,name_auto:None,rename_suggestion:None,rename_weak_at:None,rename_dismissed:false,description:None,description_suggestion:None,description_auto_done:false,hooks_off:false,
            auto_continue_off:false,scheduled_task:None,bench_env:None,bench_isolation:None }
    }
    fn catalog(paths:&[&str]) -> Value { Value::Array(paths.iter().map(|p|json!({"path":p,"label":p.trim_start_matches('/')})).collect()) }
    fn quota(path:&str,pct:f64) -> Value { json!({"provedor":"claude","id":format!("claude:{path}"),"label":path.trim_start_matches('/'),"estado":"lida","janelas":[{"pct":pct},{"pct":pct/2.0}]}) }
    fn claude(dir:&str) -> Account { Account::Claude { config_dir:dir.into() } }

    #[test]
    fn the_most_room_wins_and_the_spent_account_never_comes_back_in_its_window() {
        let spent = Spent::default();
        let cat = catalog(&["/a","/b","/c"]);
        // O cache ainda mostra a conta que acabou de bater o limite com folga: ela nunca é destino.
        let quotas = [quota("/a",10.0),quota("/b",40.0),quota("/c",20.0)];
        spent.mark("/a",2000.0,1000.0);
        assert_eq!(decide(&spec(claude("/a")),"/a",&cat,&quotas,&spent,1000.0),Decision::Switch { path:"/c".into(),label:"c".into() });
        // Na conta nova o limite bate de novo: a primeira continua gasta, sobra a outra.
        spent.mark("/c",2000.0,1000.0);
        assert_eq!(decide(&spec(claude("/c")),"/c",&cat,&quotas,&spent,1000.0),Decision::Switch { path:"/b".into(),label:"b".into() });
        spent.mark("/b",2000.0,1000.0);
        assert_eq!(decide(&spec(claude("/b")),"/b",&cat,&quotas,&spent,1000.0),Decision::Stay("limit_switch_no_room"));
        // Passado o reset, as contas voltam a valer, e a de mais folga é a primeira.
        assert_eq!(decide(&spec(claude("/b")),"/b",&cat,&quotas,&spent,2001.0),Decision::Switch { path:"/a".into(),label:"a".into() });
    }

    #[test]
    fn telemetry_no_room_says_how_far_the_accounts_got() {
        let spent = Spent::default();
        let all = |_:&str|true;
        let band = |extra:&[(&str,String)],key:&str| extra.iter().find(|(k,_)|*k == key).map(|(_,v)|v.clone()).unwrap();
        assert_eq!(no_room("/a",&catalog(&["/a"]),&[],all,&spent,1000.0).0,"no_other_account");
        let cat = catalog(&["/a","/b","/c","/d"]);
        assert_eq!(no_room("/a",&cat,&[],|path:&str|path == "/a",&spent,1000.0).0,"no_login");
        spent.mark("/b",2000.0,1000.0);
        let (cause,extra) = no_room("/a",&cat,&[quota("/b",10.0)],|path:&str|path != "/c" && path != "/d",&spent,1000.0);
        assert_eq!((cause,band(&extra,"accounts"),band(&extra,"no_login"),band(&extra,"spent")),("all_spent","2-3".into(),"2-3".into(),"1".into()));
        let unread = json!({"provedor":"claude","id":"claude:/c","label":"c","estado":"erro","janelas":[]});
        assert_eq!(no_room("/a",&cat,&[quota("/b",10.0),unread],|path:&str|path != "/d",&spent,1000.0).0,"quota_unread");
        let windowless = json!({"provedor":"claude","id":"claude:/c","label":"c","estado":"lida","janelas":[]});
        assert_eq!(no_room("/a",&cat,&[windowless],|path:&str|path != "/d",&spent,1000.0).0,"quota_no_window");
        let (cause,extra) = no_room("/a",&cat,&[quota("/c",99.5),quota("/d",100.0)],all,&spent,1000.0);
        assert_eq!((cause,band(&extra,"full"),band(&extra,"spent"),band(&extra,"quota_unread")),("all_full","2-3".into(),"1".into(),"0".into()));
        for (key,_) in &extra { assert!(hangar_telemetry::events::closed(hangar_telemetry::events::CONTEXT,key,"0").is_some(),"{key}"); }
    }

    /// Duas chaves da mesma conta no arquivo ficam com o limite mais recente: leitura anterior a ele não libera.
    #[test]
    fn merged_marks_of_one_account_keep_the_latest_limit() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("limit-spent.json");
        std::fs::write(&file,r#"{"/a":{"until":5000.0,"at":1500.0},"claude:/a":{"until":5000.0,"at":1000.0}}"#).unwrap();
        let spent = Spent::at(file);
        let mut before = quota("/a",60.0);
        before["ts"] = json!(1200.0);
        assert!(spent.blocks("/a",Some(&before),2000.0),"leitura anterior ao limite mais recente não libera");
        let mut after = quota("/a",60.0);
        after["ts"] = json!(1600.0);
        assert!(!spent.blocks("/a",Some(&after),2000.0));
        let merged = merge_spent_mark(SpentMark::Recorded {until:5000.0,at:Some(1500.0),login:None},SpentMark::Recorded {until:4000.0,at:None,login:None});
        assert!(matches!(merged,SpentMark::Recorded {until,at:None,..} if until == 5000.0),"marca sem hora segue sem liberação por leitura");
    }

    /// O diagnóstico do `limit_switch_no_room` usa o escopo da escolha: agente fora da troca não vira falta de login.
    #[test]
    fn telemetry_no_room_ignores_accounts_the_config_excludes() {
        use hangar_limit_switch::{Candidate,Harness,LimitSwitchConfig};
        let cand = |id:&str,harness:Harness,logged_in:bool,max_pct:Option<f64>| Candidate {
            credential_id:id.to_owned(),harness,label:id.to_owned(),logged_in,spent:false,max_pct,priority:None,
        };
        let candidates = [cand("claude:/a",Harness::Claude,true,Some(100.0)),cand("kimi:b",Harness::Kimi,true,Some(10.0))];
        let same_only = LimitSwitchConfig { allow_cross_harness:false,..LimitSwitchConfig::default() };
        let (cause,extra) = no_room_candidates(&candidates,Harness::Claude,"claude:/a",&same_only);
        assert_eq!(cause,"no_other_account");
        let band = |key:&str| extra.iter().find(|(k,_)|*k == key).map(|(_,v)|v.clone()).unwrap();
        assert_eq!((band("accounts"),band("no_login")),("0".to_owned(),"0".to_owned()));
        let disabled = LimitSwitchConfig { disabled_accounts:vec!["kimi:b".into()],..LimitSwitchConfig::default() };
        assert_eq!(no_room_candidates(&candidates,Harness::Claude,"claude:/a",&disabled).0,"no_other_account");
        // Com a troca entre agentes ligada, a conta do outro agente sem login segue contada como tal.
        let logged_out = [candidates[0].clone(),cand("kimi:b",Harness::Kimi,false,None)];
        assert_eq!(no_room_candidates(&logged_out,Harness::Claude,"claude:/a",&LimitSwitchConfig::default()).0,"no_login");
    }

    #[test]
    fn a_spent_account_stays_spent_after_a_restart_until_its_reset() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("limit-spent.json");
        let before = Spent::at(file.clone());
        before.mark("/a",2000.0,1000.0);
        before.mark("/b",500.0,1000.0);
        let after = Spent::at(file.clone());
        assert!(after.is_spent("/a",1000.0),"o reinício não devolve a conta esgotada");
        assert!(!after.is_spent("/a",2001.0));
        assert!(!after.is_spent("/b",1000.0));
        std::fs::write(&file,"não é json").unwrap();
        assert!(!Spent::at(file).is_spent("/a",1000.0),"arquivo ilegível começa vazio");
    }

    #[test]
    fn a_login_redone_after_the_refusal_frees_the_account() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().to_string_lossy().into_owned();
        let credentials = home.path().join(".credentials.json");
        std::fs::write(&credentials,r#"{"claudeAiOauth":{"accessToken":"novo","refreshToken":"novo"}}"#).unwrap();
        let written = relogin_at(&dir).unwrap();
        let file = home.path().join("limit-spent.json");
        let refused = written - 1.0;
        let before = Spent::at(file.clone());
        before.mark_login(&dir,refused + LOGIN_SPENT_S,refused);
        assert!(!before.is_spent(&dir,written),"login refeito depois da recusa libera a conta");
        assert!(without_relogged(read_spent(&file)).is_empty(),"a abertura lê o mesmo do arquivo");

        let suspended = Spent::default();
        suspended.mark(&dir,refused + LOGIN_SPENT_S,refused);
        assert!(suspended.is_spent(&dir,written),"conta suspensa não volta com a credencial regravada");

        let after = Spent::default();
        after.mark_login(&dir,written + 1.0 + LOGIN_SPENT_S,written + 1.0);
        assert!(after.is_spent(&dir,written + 2.0),"credencial anterior à recusa não prova o login");

        let limit_too = Spent::default();
        limit_too.mark_login(&dir,refused + LOGIN_SPENT_S,refused);
        limit_too.mark_limit(&dir,written + UNKNOWN_RESET_S,refused,"overage");
        assert!(limit_too.is_spent(&dir,written),"limite que estendeu o prazo segue valendo");
        let limit_first = Spent::default();
        limit_first.mark_limit(&dir,refused + 60.0,refused - 10.0,"overage");
        limit_first.mark_login(&dir,refused + LOGIN_SPENT_S,refused);
        assert!(limit_first.is_spent(&dir,written),"limite curto anterior à recusa segue valendo");
        let limit_after = Spent::default();
        limit_after.mark_login(&dir,refused + LOGIN_SPENT_S,refused);
        limit_after.mark_limit(&dir,written + 60.0,written,"overage");
        assert!(limit_after.is_spent(&dir,written),"limite curto depois da recusa segue valendo");

        // No macOS a credencial mora no Keychain e o arquivo não diz que o login acabou.
        if !cfg!(target_os = "macos") {
            std::fs::write(&credentials,r#"{"claudeAiOauth":{"accessToken":"","refreshToken":""}}"#).unwrap();
            assert!(before.is_spent(&dir,written),"credencial sem token não é login refeito");
        }
    }

    #[test]
    fn a_new_quota_after_the_limit_returns_the_account_to_rotation() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("limit-spent.json");
        let spent = Spent::at(file.clone());
        spent.mark_limit("/a",5000.0,1000.0,"five_hour");
        let mut recovered = quota("/a",60.0);
        recovered["ts"] = json!(1500.0);
        let rows = [recovered,quota("/b",80.0)];
        let cat = catalog(&["/a","/b"]);
        for spent in [&spent,&Spent::at(file)] {
            assert_eq!(decide(&spec(claude("/b")),"/b",&cat,&rows,spent,2000.0),
                Decision::Switch { path:"/a".into(),label:"a".into() });
        }
    }

    #[test]
    fn a_failed_refresh_does_not_undo_a_confirmed_quota_recovery() {
        let spent = Spent::default();
        spent.mark_limit("/a",5000.0,1000.0,"seven_day");
        let mut recovered = quota("/a",60.0);
        recovered["ts"] = json!(1500.0);
        let mut cache = crate::accounts::quotas::cache::QuotaCache::default();
        cache.update("claude:/a",recovered,1500.0);
        cache.update("claude:/a",json!({"estado":"indisponivel","motivo":"http-429"}),1700.0);
        let rows = [cache.get("claude:/a").unwrap(),quota("/b",80.0)];
        assert_eq!(decide(&spec(claude("/b")),"/b",&catalog(&["/a","/b"]),&rows,&spent,2000.0),
            Decision::Switch { path:"/a".into(),label:"a".into() });
    }

    #[test]
    fn stale_unread_or_full_quotas_do_not_clear_the_limit() {
        let spent = Spent::default();
        spent.mark_limit("/a",5000.0,1000.0,"five_hour");
        let cat = catalog(&["/a","/b"]);
        let base = quota("/a",60.0);
        for (label,patch) in [
            ("anterior",json!({"ts":900.0})),
            ("mesma hora",json!({"ts":1000.0})),
            ("sem hora",json!({"ts":null})),
            ("hora futura",json!({"ts":3000.0})),
            ("login vencido",json!({"ts":1500.0,"estado":"expirada"})),
            ("cache preservado após 429",json!({"ts":900.0,"motivo":"http-429"})),
            ("limite geral",json!({"ts":1500.0,"janelas":[{"pct":100.0}]})),
            ("limite do modelo",json!({"ts":1500.0,"janelas":[{"pct":60.0},{"pct":100.0,"por_modelo":true}]})),
            ("sem janelas",json!({"ts":1500.0,"janelas":[]})),
            ("percentual ausente",json!({"ts":1500.0,"janelas":[{}]})),
        ] {
            let mut row = base.clone();
            row.as_object_mut().unwrap().extend(patch.as_object().unwrap().clone());
            assert_eq!(decide(&spec(claude("/b")),"/b",&cat,&[row,quota("/b",80.0)],&spent,2000.0),
                Decision::Stay("limit_switch_no_room"),"{label}");
        }
    }

    #[test]
    fn available_quota_does_not_clear_a_login_refusal() {
        let spent = Spent::default();
        spent.mark("/a",5000.0,1000.0);
        let mut row = quota("/a",60.0);
        row["ts"] = json!(1500.0);
        assert_eq!(decide(&spec(claude("/b")),"/b",&catalog(&["/a","/b"]),&[row,quota("/b",80.0)],&spent,2000.0),
            Decision::Stay("limit_switch_no_room"));
    }

    #[test]
    fn a_limit_the_quota_reading_does_not_show_waits_for_its_reset() {
        let spent = Spent::default();
        spent.mark_limit("/a",5000.0,1000.0,"overage");
        let mut row = quota("/a",60.0);
        row["ts"] = json!(1500.0);
        let cat = catalog(&["/a","/b"]);
        assert_eq!(decide(&spec(claude("/b")),"/b",&cat,&[row.clone(),quota("/b",80.0)],&spent,2000.0),
            Decision::Stay("limit_switch_no_room"));
        assert_eq!(decide(&spec(claude("/b")),"/b",&cat,&[row,quota("/b",80.0)],&spent,5001.0),
            Decision::Switch { path:"/a".into(),label:"a".into() });
    }

    #[test]
    fn a_new_mark_neither_shortens_a_live_one_nor_clears_a_login_refusal() {
        let mut row = quota("/a",60.0);
        row["ts"] = json!(1500.0);
        let cat = catalog(&["/a","/b"]);
        let room = |spent:&Spent,now:f64| decide(&spec(claude("/b")),"/b",&cat,&[row.clone(),quota("/b",80.0)],spent,now);
        // Login recusado e, na mesma hora, outra sessão bate o limite: a leitura com folga não prova o login.
        let login_then_limit = Spent::default();
        login_then_limit.mark("/a",4600.0,1000.0);
        login_then_limit.mark_limit("/a",5000.0,1000.0,"five_hour");
        assert_eq!(room(&login_then_limit,2000.0),Decision::Stay("limit_switch_no_room"));
        // A recusa do login não encurta o limite de vários dias para uma hora.
        let limit_then_login = Spent::default();
        limit_then_login.mark_limit("/a",9000.0,1000.0,"seven_day");
        limit_then_login.mark("/a",4600.0,1000.0);
        assert!(limit_then_login.is_spent("/a",8000.0));
        // Marca vencida não contamina a nova.
        let expired = Spent::default();
        expired.mark("/a",900.0,500.0);
        expired.mark_limit("/a",5000.0,1000.0,"five_hour");
        assert_eq!(room(&expired,2000.0),Decision::Switch { path:"/a".into(),label:"a".into() });
    }

    #[test]
    fn available_quota_does_not_clear_a_legacy_login_refusal() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("limit-spent.json");
        std::fs::write(&file,json!({(resolved_path("/a")):3000.0}).to_string()).unwrap();
        std::fs::File::options().write(true).open(&file).unwrap().set_times(std::fs::FileTimes::new()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1000))).unwrap();
        let mut row = quota("/a",60.0);
        row["ts"] = json!(1500.0);
        assert_eq!(decide(&spec(claude("/b")),"/b",&catalog(&["/a","/b"]),&[row,quota("/b",80.0)],&Spent::at(file),2000.0),
            Decision::Stay("limit_switch_no_room"));
    }

    #[test]
    fn legacy_limits_use_the_file_date_and_keep_it_when_another_account_is_marked() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("limit-spent.json");
        std::fs::write(&file,json!({(resolved_path("/a")):5000.0}).to_string()).unwrap();
        std::fs::File::options().write(true).open(&file).unwrap().set_times(std::fs::FileTimes::new()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1000))).unwrap();
        let spent = Spent::at(file.clone());
        spent.mark_limit("/b",6000.0,1900.0,"five_hour");
        let reloaded = Spent::at(file);
        let cat = catalog(&["/a","/b"]);
        for (at,expected) in [(900.0,Decision::Stay("limit_switch_no_room")),
            (1500.0,Decision::Switch { path:"/a".into(),label:"a".into() })] {
            let mut row = quota("/a",60.0);
            row["ts"] = json!(at);
            assert_eq!(decide(&spec(claude("/b")),"/b",&cat,&[row,quota("/b",80.0)],&reloaded,2000.0),expected);
        }
    }

    #[test]
    fn full_unread_or_unknown_accounts_are_no_room() {
        let spent = Spent::default();
        let cat = catalog(&["/a","/b","/c"]);
        let unread = json!({"provedor":"claude","id":"claude:/c","label":"c","estado":"erro"});
        let quotas = [quota("/a",10.0),quota("/b",99.5),unread,quota("/z",0.0)];
        assert_eq!(decide(&spec(claude("/a")),"/a",&cat,&quotas,&spent,1000.0),Decision::Stay("limit_switch_no_room"));
    }

    #[test]
    fn the_same_limit_read_again_does_not_switch_twice() {
        let switcher = Switcher::default();
        let limit = UsageLimit { window:"five_hour".into(),resets_at:Some(1000.0) };
        assert!(switcher.first_time("s",&limit));
        assert!(!switcher.first_time("s",&limit),"o plugin e o ator podem avisar o mesmo fim de turno");
        assert!(switcher.first_time("s",&UsageLimit { window:"five_hour".into(),resets_at:Some(2000.0) }),"a conta nova bateu o dela");
        assert!(switcher.first_time("other",&limit));
    }

    #[tokio::test]
    async fn the_runtime_hands_the_stopped_session_to_the_switcher() {
        let runtime = crate::runtime::gateway::RuntimeRegistry::new("i".into());
        let limit = UsageLimit { window:"seven_day".into(),resets_at:None };
        let make = |name:&str|LimitHit { name:name.into(),provider:"codex".into(),account:None,limit:limit.clone() };
        runtime.usage_limit(make("lost"));
        let (sink,mut hits) = tokio::sync::mpsc::unbounded_channel();
        runtime.set_limit_sink(sink);
        runtime.usage_limit(make("s1"));
        let hit = hits.try_recv().unwrap();
        assert_eq!((hit.name.as_str(),hit.provider.as_str(),hit.limit),("s1","codex",limit));
        assert!(hits.try_recv().is_err());
    }

    struct Fake {
        config: Mutex<hangar_limit_switch::LimitSwitchConfig>,
        /// O arquivo da configuração existe e não se lê.
        config_unreadable:std::sync::atomic::AtomicBool,
        spec:Mutex<SessionSpec>,
        /// Se preenchida, substitui a derivação automática de contas a partir de `quotas`.
        custom_accounts: Mutex<Option<Vec<AccountEntry>>>,
        /// Defaults de `(model, effort)` por harness destino.
        defaults: Mutex<BTreeMap<hangar_limit_switch::Harness, (Option<String>, Option<String>)>>,
        quotas:Mutex<Result<Vec<Value>,String>>,
        /// O que a releitura sob demanda do Antigravity grava no lugar das cotas.
        refreshed_quotas:Mutex<Option<Vec<Value>>>,
        /// Respostas da reabertura/transferência, na ordem; vazia = feita.
        reopens:Mutex<Vec<Reopen>>,
        log:Mutex<Vec<String>>,
        diary:Mutex<Vec<String>>,
        problems:Mutex<Vec<LimitProblem>>,
        /// A sessão fechou ou foi renomeada antes da troca.
        gone:std::sync::atomic::AtomicBool,
        /// A pessoa troca a conta pelo `/conta` durante a espera entre tentativas.
        on_pause:Mutex<Option<String>>,
        /// A pessoa troca a conta pelo `/conta` enquanto a troca lê o catálogo de contas.
        on_accounts:Mutex<Option<String>>,
        /// A vida nova nunca recebe o recado.
        undelivered:std::sync::atomic::AtomicBool,
        /// O `/input` do recado recusa.
        continue_fails:std::sync::atomic::AtomicBool,
        /// A tela do pane: com o menu do limite aberto, a reabertura recusa até ele fechar.
        screen:Mutex<String>,
        /// Contas cujo login foi apagado.
        no_login:Mutex<Vec<String>>,
        /// Uma troca de agente espera a sessão.
        handoff:std::sync::atomic::AtomicBool,
        clock:Mutex<f64>,
        /// Quem começou o turno parado: o recado para continuar o passa ao Hangar, a pessoa o devolve a ela.
        auto_turn:Mutex<Option<bool>>,
    }

    impl Fake {
        fn new(dir:&str,quotas:Vec<Value>) -> Self {
            Fake { config: Mutex::new(hangar_limit_switch::LimitSwitchConfig::default()), config_unreadable:Default::default(), spec:Mutex::new(spec(claude(dir))),
                custom_accounts: Mutex::new(None), defaults: Mutex::new(BTreeMap::new()), quotas:Mutex::new(Ok(quotas)), refreshed_quotas:Mutex::new(None),
                reopens:Mutex::new(Vec::new()),log:Mutex::new(Vec::new()),diary:Mutex::new(Vec::new()),problems:Mutex::new(Vec::new()),gone:Default::default(),
                on_pause:Mutex::new(None),on_accounts:Mutex::new(None),undelivered:Default::default(),continue_fails:Default::default(),screen:Mutex::new(String::new()),no_login:Mutex::new(Vec::new()),handoff:Default::default(),
                clock:Mutex::new(1000.0),auto_turn:Mutex::new(Some(false)) }
        }
        fn log(&self) -> Vec<String> { self.log.lock().unwrap().clone() }
        fn diary(&self) -> Vec<String> { self.diary.lock().unwrap().clone() }
    }

    impl Host for Fake {
        fn config(&self) -> BoxFuture<'_, Option<hangar_limit_switch::LimitSwitchConfig>> {
            Box::pin(async move {
                (!self.config_unreadable.load(std::sync::atomic::Ordering::Relaxed)).then(||self.config.lock().unwrap().clone())
            })
        }
        fn spec<'a>(&'a self,_:&'a str) -> BoxFuture<'a,Option<Result<SessionSpec,String>>> {
            Box::pin(async move { (!self.gone.load(std::sync::atomic::Ordering::Relaxed)).then(||Ok(self.spec.lock().unwrap().clone())) })
        }
        fn account_dir(&self,config_dir:Option<&str>) -> String { config_dir.unwrap_or("/default").to_owned() }
        fn spec_credential_id<'a>(&'a self, _name: &'a str, spec: &'a SessionSpec) -> BoxFuture<'a, String> {
            Box::pin(async move {
                match (&spec.provider, &spec.account) {
                    (AgentProvider::Claude, Account::Claude { config_dir }) => format!("claude:{}", resolved_path(config_dir)),
                    (AgentProvider::Antigravity, Account::Claude { config_dir }) => format!("antigravity:{}", resolved_path(config_dir)),
                    (AgentProvider::Antigravity, _) => format!("antigravity:{}", resolved_path("/agy-default")),
                    (AgentProvider::Codex, Account::Codex { account_id }) => format!("codex:{}", resolved_path(&format!("/codex-{account_id}"))),
                    (AgentProvider::Codex, _) => format!("codex:{}", resolved_path("/codex-default")),
                    (AgentProvider::Kimi, _) => "kimi:managed:kimi-code".into(),
                    _ => format!("claude:{}", resolved_path("/default")),
                }
            })
        }
        fn hit_credential_id<'a>(&'a self, provider: &'a str, account: Option<&'a str>) -> BoxFuture<'a, String> {
            Box::pin(async move {
                match (provider, account) {
                    (_, Some(acc)) if acc.starts_with("claude:") || acc.starts_with("codex:") || acc.starts_with("antigravity:") || acc.starts_with("kimi:") => spent_key(acc),
                    ("claude", acc) => format!("claude:{}", resolved_path(&self.account_dir(acc))),
                    ("antigravity", Some(dir)) => format!("antigravity:{}", resolved_path(dir)),
                    ("antigravity", None) => format!("antigravity:{}", resolved_path("/agy-default")),
                    ("codex", Some(dir)) if dir.starts_with('/') => format!("codex:{}", resolved_path(dir)),
                    ("codex", Some(acc)) => format!("codex:{}", resolved_path(&format!("/codex-{acc}"))),
                    ("codex", None) => format!("codex:{}", resolved_path("/codex-default")),
                    ("kimi", Some(p)) => format!("kimi:{p}"),
                    ("kimi", None) => "kimi:managed:kimi-code".into(),
                    _ => spent_key(account.unwrap_or("/default")),
                }
            })
        }
        fn accounts(&self) -> BoxFuture<'_, Result<Vec<AccountEntry>, String>> {
            Box::pin(async move {
                if let Some(dir) = self.on_accounts.lock().unwrap().take() { *self.spec.lock().unwrap() = spec(claude(&dir)); }
                if let Some(custom) = self.custom_accounts.lock().unwrap().clone() {
                    return Ok(custom);
                }
                let quotas = match self.quotas.lock().unwrap().clone() {
                    Ok(rows) => rows,
                    Err(_) => Vec::new(),
                };
                let mut out = Vec::new();
                for row in &quotas {
                    if let Some(id) = row["id"].as_str()
                        && let Some(path) = id.strip_prefix("claude:")
                    {
                        out.push(AccountEntry {
                            credential_id: format!("claude:{}", resolved_path(path)),
                            harness: hangar_limit_switch::Harness::Claude,
                            label: row["label"].as_str().unwrap_or(path).to_owned(),
                            logged_in: self.logged_in(path),
                        });
                    }
                }
                Ok(out)
            })
        }
        fn refresh_antigravity_quota_if_stale(&self) -> BoxFuture<'_, ()> {
            Box::pin(async move {
                self.log.lock().unwrap().push("refresh_agy".into());
                if let Some(rows) = self.refreshed_quotas.lock().unwrap().take() { *self.quotas.lock().unwrap() = Ok(rows); }
            })
        }
        fn quotas(&self) -> BoxFuture<'_,Result<Vec<Value>,String>> { Box::pin(async move { self.quotas.lock().unwrap().clone() }) }
        fn harness_defaults(&self, harness: hangar_limit_switch::Harness) -> (Option<String>, Option<String>) {
            self.defaults.lock().unwrap().get(&harness).cloned().unwrap_or((None, None))
        }
        fn reopen<'a>(&'a self,_:&'a str,_:&'a SessionSpec,path:&'a str) -> BoxFuture<'a,Reopen> {
            Box::pin(async move {
                self.log.lock().unwrap().push(format!("reopen {path}"));
                let mut reopens = self.reopens.lock().unwrap();
                let outcome = if reopens.is_empty() { Reopen::Done } else { reopens.remove(0) };
                if outcome == Reopen::Done { *self.spec.lock().unwrap() = spec(claude(path)); }
                outcome
            })
        }
        fn transfer<'a>(&'a self, _name: &'a str, credential_id: &'a str, model: Option<String>, effort: Option<String>) -> BoxFuture<'a, Reopen> {
            Box::pin(async move {
                self.log.lock().unwrap().push(format!(
                    "transfer {credential_id} model={} effort={}",
                    model.as_deref().unwrap_or("-"),
                    effort.as_deref().unwrap_or("-")
                ));
                let mut reopens = self.reopens.lock().unwrap();
                if reopens.is_empty() { Reopen::Done } else { reopens.remove(0) }
            })
        }
        fn reload<'a>(&'a self,_:&'a str) -> BoxFuture<'a,Reopen> {
            Box::pin(async move {
                self.log.lock().unwrap().push("reload".into());
                let mut reopens = self.reopens.lock().unwrap();
                if reopens.is_empty() { Reopen::Done } else { reopens.remove(0) }
            })
        }
        fn logged_in(&self,path:&str) -> bool { !self.no_login.lock().unwrap().iter().any(|dead|dead == path) }
        fn handoff_held(&self,_:&str) -> bool { self.handoff.load(std::sync::atomic::Ordering::Relaxed) }
        fn turn_auto_continued<'a>(&'a self,_:&'a str) -> BoxFuture<'a,Option<bool>> { Box::pin(async move { *self.auto_turn.lock().unwrap() }) }
        fn release<'a>(&'a self,_:&'a str) -> BoxFuture<'a,()> { Box::pin(async move { self.log.lock().unwrap().push("release".into()); }) }
        fn pause(&self) -> BoxFuture<'_,()> {
            Box::pin(async move {
                self.log.lock().unwrap().push("pause".into());
                if let Some(dir) = self.on_pause.lock().unwrap().take() { *self.spec.lock().unwrap() = spec(claude(&dir)); }
            })
        }
        fn show_problem<'a>(&'a self,_:&'a str,problem:LimitProblem) -> BoxFuture<'a,()> {
            Box::pin(async move { self.problems.lock().unwrap().push(problem); })
        }
        fn diary(&self,_:&str,code:&str,_:&'static str) { self.diary.lock().unwrap().push(code.to_owned()); }
        fn now(&self) -> f64 { *self.clock.lock().unwrap() }
        fn dismiss_limit_menu<'a>(&'a self,_:&'a str) -> BoxFuture<'a,Result<bool,String>> {
            Box::pin(async move {
                let mut screen = self.screen.lock().unwrap();
                if !limit_menu_open(&screen) { return Ok(false); }
                self.log.lock().unwrap().push("esc".into());
                screen.clear();
                // Fechado o menu, a sessão para de recusar.
                self.reopens.lock().unwrap().retain(|r|!matches!(r,Reopen::Busy(code) if code=="erro_sessao_esperando_resposta"));
                Ok(true)
            })
        }
        fn send_continue<'a>(&'a self,_:&'a str) -> BoxFuture<'a,Result<bool,String>> {
            Box::pin(async move {
                self.log.lock().unwrap().push("continue".into());
                if self.continue_fails.load(std::sync::atomic::Ordering::Relaxed) { return Err("erro_sessao_trabalhando".into()); }
                *self.auto_turn.lock().unwrap() = Some(true);
                Ok(!self.undelivered.load(std::sync::atomic::Ordering::Relaxed))
            })
        }
    }

    fn hit(account:&str,reset:f64) -> LimitHit {
        LimitHit { name:"s".into(),provider:"claude".into(),account:Some(account.into()),limit:UsageLimit { window:"five_hour".into(),resets_at:Some(reset) } }
    }

    fn refused(account:&str) -> AuthHit { AuthHit { name:"s".into(),account:Some(account.into()),code:"authentication_failed".into() } }

    /// O login recusado várias vezes em poucos segundos: duas continuações seguidas sem resposta real e o teto
    /// barra antes de reabrir. Nada recarrega, nada troca de conta e nenhuma conta fica gasta.
    #[tokio::test]
    async fn repeated_login_refusals_stop_continuing_after_the_chain() {
        let fake = Fake::new("/a",vec![quota("/a",10.0),quota("/b",60.0),quota("/c",20.0)]);
        let home = tempfile::tempdir().unwrap();
        let ledger = Arc::new(Mutex::new(Ledger::load(hangar_auto_continue::ledger::path(home.path()))));
        let switcher = Switcher { ledger:Some(ledger),..Switcher::default() };
        let moves = |fake:&Fake| fake.log().into_iter().filter(|line|line == "reload" || line.starts_with("reopen")).count();
        let mut moved = Vec::new();
        for (i,account) in ["/a","/a","/c","/c"].into_iter().enumerate() {
            *fake.clock.lock().unwrap() = 1000.0 + 10.0 * i as f64;
            switcher.handle_auth(&fake,refused(account)).await;
            moved.push(moves(&fake));
        }
        assert_eq!(fake.log().iter().filter(|line|*line == "continue").count(),2,"{:?}",fake.log());
        assert_eq!(moved,vec![1,2,2,2],"a terceira e a quarta recusa não recarregam nem reabrem");
        assert_eq!(fake.diary().iter().filter(|code|*code == "auto_continue_capped:chain").count(),2,"{:?}",fake.diary());
        assert!(!switcher.spent.is_spent("/c",1040.0),"a recusa barrada não marca a conta gasta");
        assert_eq!(fake.spec.lock().unwrap().account,claude("/c"),"a sessão não muda de conta depois do teto");
        assert_eq!(fake.problems.lock().unwrap().last(),Some(&LimitProblem::Failed { code:CAPPED.into() }));
        assert_eq!(fake.log().iter().filter(|line|*line == "release").count(),4,"toda recusa solta a fila");
    }

    /// Depois do teto o aviso pede uma mensagem: o turno da pessoa recusado de novo reabre, como sempre.
    #[tokio::test]
    async fn a_person_message_after_the_cap_reopens_again() {
        let fake = Fake::new("/a",vec![quota("/a",10.0),quota("/b",60.0),quota("/c",20.0)]);
        let home = tempfile::tempdir().unwrap();
        let ledger = Arc::new(Mutex::new(Ledger::load(hangar_auto_continue::ledger::path(home.path()))));
        let switcher = Switcher { ledger:Some(ledger),..Switcher::default() };
        let count = |fake:&Fake,what:&str| fake.log().iter().filter(|line|*line == what).count();
        for (i,account) in ["/a","/a","/c"].into_iter().enumerate() {
            *fake.clock.lock().unwrap() = 1000.0 + 10.0 * i as f64;
            switcher.handle_auth(&fake,refused(account)).await;
        }
        assert_eq!(count(&fake,"continue"),2);
        assert_eq!(fake.problems.lock().unwrap().last(),Some(&LimitProblem::Failed { code:CAPPED.into() }));
        *fake.auto_turn.lock().unwrap() = Some(false);
        *fake.clock.lock().unwrap() = 1060.0;
        switcher.handle_auth(&fake,refused("/c")).await;
        assert_eq!(count(&fake,"reload"),2,"{:?}",fake.log());
        assert_eq!(count(&fake,"continue"),3);
        assert_eq!(fake.diary().iter().filter(|code|code.starts_with("auto_continue_capped")).count(),1,"{:?}",fake.diary());
        assert_eq!(fake.problems.lock().unwrap().last(),Some(&LimitProblem::Clear));
    }

    /// Provedor não suportado (Pi), aviso de uma vida que já mudou de conta: o vigia nunca continuaria, e o teto não aparece. O aviso que
    /// trocaria de conta é barrado antes de marcar a conta gasta.
    #[tokio::test]
    async fn the_cap_is_checked_only_where_the_switch_would_continue() {
        let fake = Fake::new("/a",vec![quota("/a",10.0),quota("/b",60.0),quota("/c",20.0)]);
        let home = tempfile::tempdir().unwrap();
        let ledger = Arc::new(Mutex::new(Ledger::load(hangar_auto_continue::ledger::path(home.path()))));
        for (at,key) in [(990.0,"x"),(995.0,"y")] { ledger.lock().unwrap().record("s",Source::Transient,key,StopKind::Network,at); }
        let switcher = Switcher { ledger:Some(ledger),..Switcher::default() };
        *fake.auto_turn.lock().unwrap() = Some(true);
        switcher.handle(&fake,LimitHit { provider:"pi".into(),..hit("/a",9000.0) }).await;
        switcher.handle(&fake,hit("/b",9100.0)).await;
        assert!(!fake.diary().iter().any(|code|code.starts_with("auto_continue_capped")),"{:?}",fake.diary());
        assert!(fake.problems.lock().unwrap().is_empty());
        switcher.handle(&fake,hit("/a",9200.0)).await;
        assert_eq!(fake.diary().iter().filter(|code|*code == "auto_continue_capped:chain").count(),1,"{:?}",fake.diary());
        assert!(switcher.spent.is_spent("/a",1000.0),"barrado, a conta que bateu o limite fica gasta para as outras sessões");
        assert!(!switcher.spent.is_spent("/b",1000.0));
        assert!(!fake.log().iter().any(|line|line.starts_with("reopen")));
        assert_eq!(fake.problems.lock().unwrap().last(),Some(&LimitProblem::Failed { code:CAPPED.into() }));
    }

    #[test]
    fn every_cap_says_its_own_detail() {
        assert_eq!(capped_detail(Cap::Chain),CAPPED);
        assert_eq!(capped_detail(Cap::Hourly),"auto_continue_capped:hourly");
        assert_eq!(capped_detail(Cap::Once),"auto_continue_capped:once");
    }

    #[test]
    fn the_turn_belongs_to_whoever_wrote_the_last_user_message() {
        use hangar_api::chat::{ChatEvent,ChatKind};
        let user = |text:&str|ChatEvent { kind:ChatKind::UserMsg,text:Some(text.into()),..ChatEvent::default() };
        let reply = ChatEvent { kind:ChatKind::AssistantMsg,text:Some("ok".into()),..ChatEvent::default() };
        assert_eq!(turn_auto_continued(&[user("faz x"),reply.clone(),user(CONTINUE),reply.clone()]),Some(true));
        assert_eq!(turn_auto_continued(&[user(CONTINUE),reply.clone(),user("continua")]),Some(false));
        assert_eq!(turn_auto_continued(&[reply]),None);
    }

    /// Com login no disco, reabrir resolve o token velho da memória; a segunda recusa leva a outra conta.
    #[tokio::test]
    async fn a_refused_login_reopens_once_and_the_second_refusal_moves_the_session() {
        let fake = Fake::new("/a",vec![quota("/a",10.0),quota("/b",60.0),quota("/c",20.0)]);
        let switcher = Switcher::default();
        switcher.handle_auth(&fake,refused("/a")).await;
        assert_eq!(fake.log(),vec!["reload","release","continue"]);
        assert_eq!(fake.diary(),vec!["login_reopened","limit_switch_continue_delivered"]);
        assert_eq!(*fake.problems.lock().unwrap(),vec![LimitProblem::Clear]);
        switcher.handle_auth(&fake,refused("/a")).await;
        assert_eq!(fake.log()[3..],["reopen /c","release","continue"]);
        assert!(switcher.spent.is_spent("/a",1000.0 + LOGIN_SPENT_S - 1.0),"a conta recusada não volta a ser destino");
        assert!(!switcher.spent.is_spent("/a",1000.0 + LOGIN_SPENT_S + 1.0));
    }

    /// O CLI apagou o token: reabrir na mesma conta só repetiria a recusa.
    #[tokio::test]
    async fn an_erased_login_skips_the_reopen_and_never_picks_an_account_without_login() {
        let fake = Fake::new("/a",vec![quota("/a",10.0),quota("/b",60.0),quota("/c",20.0)]);
        fake.no_login.lock().unwrap().extend(["/a".to_owned(),"/c".to_owned()]);
        Switcher::default().handle_auth(&fake,refused("/a")).await;
        assert_eq!(fake.log(),vec!["reopen /b","release","continue"],"/c tem mais folga, mas está sem login");
        assert_eq!(fake.diary(),vec!["login_switched","limit_switch_continue_delivered"]);
    }

    #[tokio::test]
    async fn no_account_left_shows_the_lost_login_and_lets_the_queue_go() {
        let fake = Fake::new("/a",vec![quota("/a",10.0),quota("/b",60.0)]);
        fake.no_login.lock().unwrap().extend(["/a".to_owned(),"/b".to_owned()]);
        Switcher::default().handle_auth(&fake,refused("/a")).await;
        assert_eq!(fake.log(),vec!["release"]);
        assert_eq!(*fake.problems.lock().unwrap(),vec![LimitProblem::LoginLost { code:"limit_switch_no_room".into() }]);
    }

    /// Contas que recusam todas (organização bloqueada, por exemplo) não revezam sem fim.
    #[tokio::test]
    async fn accounts_that_all_refuse_end_in_the_lost_login() {
        let fake = Fake::new("/a",vec![quota("/a",10.0),quota("/b",20.0)]);
        let switcher = Switcher::default();
        for account in ["/a","/a","/b","/b"] { switcher.handle_auth(&fake,refused(account)).await; }
        let moves:Vec<String> = fake.log().into_iter().filter(|line|line.starts_with("reopen") || line == "reload").collect();
        assert_eq!(moves,vec!["reload","reopen /b","reload"]);
        assert_eq!(fake.problems.lock().unwrap().last(),Some(&LimitProblem::LoginLost { code:"limit_switch_no_room".into() }));
    }

    #[tokio::test]
    async fn a_reopen_that_fails_moves_the_session_and_a_late_refusal_is_dropped() {
        let fake = Fake::new("/a",vec![quota("/a",10.0),quota("/c",20.0)]);
        fake.reopens.lock().unwrap().push(Reopen::Failed("erro_reabertura".into()));
        Switcher::default().handle_auth(&fake,refused("/a")).await;
        assert_eq!(fake.log(),vec!["reload","reopen /c","release","continue"]);
        let fake = Fake::new("/b",vec![quota("/c",20.0)]);
        Switcher::default().handle_auth(&fake,refused("/a")).await;
        assert_eq!(fake.log(),vec!["release"],"a pessoa já trocou de conta");
        assert!(fake.problems.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_stopped_session_reopens_in_the_roomiest_account_and_is_told_to_continue() {
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/b",60.0),quota("/c",20.0)]);
        Switcher::default().handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.log(),vec!["reopen /c","release","continue"],"reabre, solta a fila e só então manda o recado");
        assert_eq!(fake.diary(),vec!["switched","limit_switch_continue_delivered"]);
    }

    /// A troca de agente à espera leva a conversa ao Codex: nem o limite nem o login recusado reabrem o Claude.
    #[tokio::test]
    async fn a_held_handoff_keeps_the_session_out_of_any_reopen() {
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/b",60.0),quota("/c",20.0)]);
        fake.handoff.store(true,std::sync::atomic::Ordering::Relaxed);
        let switcher = Switcher::default();
        switcher.handle(&fake,hit("/a",2000.0)).await;
        assert!(switcher.spent.is_spent("/a",1500.0),"a conta que bateu o limite fica gasta para as outras sessões");
        switcher.handle_auth(&fake,refused("/a")).await;
        assert_eq!(fake.log(),vec!["release","release"]);
        assert_eq!(fake.diary(),vec!["limit_switch_handoff","limit_switch_handoff"]);
        fake.handoff.store(false,std::sync::atomic::Ordering::Relaxed);
        switcher.handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.log()[2..],["reopen /c","release","continue"],"o mesmo aviso vale de novo depois da troca desfeita");
    }

    /// Login recusado com a troca de agente à espera: a sessão não reabre, e a conta fica gasta para as outras salvo
    /// token velho com login bom no disco e a recarga da janela ainda por usar.
    #[tokio::test]
    async fn a_refused_login_during_a_held_handoff_still_marks_the_account_spent() {
        let cases = [("authentication_failed",false,false,true),("authentication_failed",true,false,false),("authentication_failed",true,true,true),("oauth_org_not_allowed",true,false,true)];
        for (code,disk_login,retry_used,spent) in cases {
            let fake = Fake::new("/a",vec![quota("/a",10.0),quota("/b",60.0)]);
            fake.handoff.store(true,std::sync::atomic::Ordering::Relaxed);
            if !disk_login { fake.no_login.lock().unwrap().push("/a".to_owned()); }
            let switcher = Switcher::default();
            if retry_used { assert!(switcher.first_retry("s","/a",fake.now())); }
            switcher.handle_auth(&fake,AuthHit { code:code.into(),..refused("/a") }).await;
            assert_eq!(switcher.spent.is_spent("/a",1500.0),spent,"{code} login no disco={disk_login} recarga usada={retry_used}");
            assert_eq!(fake.log(),vec!["release"],"{code}: nada reabre");
            assert_eq!(fake.diary(),vec!["limit_switch_handoff"],"{code}");
        }
    }

    /// O login acabado no acordar ou recusado na subida gasta a conta como login recusado: refeito o login, ela volta.
    #[tokio::test]
    async fn a_login_refused_at_wake_or_start_frees_the_account_with_the_next_login() {
        for code in [crate::runtime::gateway::WAKE_LOGIN_NEEDED,crate::runtime::claude_reopen::RELAUNCH_LOGIN_REFUSED] {
            let home = tempfile::tempdir().unwrap();
            let dir = home.path().to_string_lossy().into_owned();
            let fake = Fake::new(&dir,vec![quota(&dir,10.0)]);
            fake.no_login.lock().unwrap().push(dir.clone());
            let switcher = Switcher::default();
            switcher.handle_auth(&fake,AuthHit { code:code.into(),..refused(&dir) }).await;
            assert!(switcher.spent.is_spent(&dir,fake.now()),"{code}: gasta enquanto o login não volta");
            std::fs::write(home.path().join(".credentials.json"),r#"{"claudeAiOauth":{"accessToken":"novo","refreshToken":"novo"}}"#).unwrap();
            assert!(!switcher.spent.is_spent(&dir,fake.now()),"{code}: o login refeito libera a conta");
        }
    }

    /// "Recebeu o recado" só com a entrega confirmada; sem ela, o diário diz que está na fila da vida nova.
    #[tokio::test]
    async fn the_continue_note_counts_only_once_delivered() {
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/b",60.0),quota("/c",20.0)]);
        fake.undelivered.store(true,std::sync::atomic::Ordering::Relaxed);
        Switcher::default().handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.diary(),vec!["switched","limit_switch_continue_pending"]);
    }

    /// O recado que não sai deixa a sessão parada no aviso de limite: a linha mostra isso, em vez de limpar.
    #[tokio::test]
    async fn a_continue_note_that_fails_shows_on_the_session_row() {
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/c",20.0)]);
        fake.continue_fails.store(true,std::sync::atomic::Ordering::Relaxed);
        Switcher::default().handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(*fake.problems.lock().unwrap(),vec![LimitProblem::Failed { code:"limit_switch_continue_failed:erro_sessao_trabalhando".into() }]);
    }

    #[tokio::test]
    async fn the_new_account_hitting_a_limit_with_the_same_reset_switches_again() {
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/b",60.0),quota("/c",20.0)]);
        let switcher = Switcher::default();
        switcher.handle(&fake,hit("/a",2000.0)).await;
        // O reset é arredondado: a conta nova bate o limite dela com o mesmo `resetsAt`.
        switcher.handle(&fake,hit("/c",2000.0)).await;
        let reopens:Vec<String> = fake.log().into_iter().filter(|line|line.starts_with("reopen")).collect();
        assert_eq!(reopens,vec!["reopen /c","reopen /b"]);
    }

    #[tokio::test]
    async fn a_late_limit_from_the_account_the_session_already_left_is_dropped() {
        let fake = Fake::new("/b",vec![quota("/a",100.0),quota("/b",60.0),quota("/c",20.0)]);
        let switcher = Switcher::default();
        // O aviso veio da conta /a, mas a pessoa já trocou a sessão para /b pelo /conta.
        switcher.handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.log(),vec!["release"]);
        assert!(!switcher.spent.is_spent("/b",1000.0),"a conta atual não bateu limite nenhum");
    }

    /// O menu como o Claude Code 2.1.302 o desenha ao bater o limite (opções do binário).
    const LIMIT_MENU:&str = "  ⎿  You've hit your session limit · resets 2pm\n\n╭──────────────────────────────────────────────╮\n│ What do you want to do?                      │\n│                                              │\n│ ❯ 1. Stop and wait for limit to reset        │\n│   2. Wait here, then continue automatically when the limit resets │\n│   3. Upgrade your plan                       │\n╰──────────────────────────────────────────────╯\n";

    #[test]
    fn the_limit_menu_is_recognised_only_on_the_bottom_of_the_pane() {
        assert!(limit_menu_open(LIMIT_MENU));
        assert!(!limit_menu_open("❯ \n"));
        let scrolled = format!("{LIMIT_MENU}{}", "linha da conversa\n".repeat(30));
        assert!(!limit_menu_open(&scrolled),"o menu que subiu com a conversa já foi respondido");
    }

    /// A sessão parada no menu do limite recusa a reabertura com pergunta aberta: a troca fecha o menu com Esc
    /// (o Cancelar, nunca a opção de créditos) e reabre, sem esperar a pessoa. Cada recusa vai ao diário.
    #[tokio::test]
    async fn the_switch_closes_the_limit_menu_itself_and_reopens() {
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/c",20.0)]);
        *fake.screen.lock().unwrap() = LIMIT_MENU.into();
        fake.reopens.lock().unwrap().extend((0..BUSY_TRIES).map(|_|Reopen::Busy("erro_sessao_esperando_resposta".into())));
        Switcher::default().handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.log(),vec!["reopen /c","esc","pause","reopen /c","release","continue"]);
        assert_eq!(fake.diary(),vec!["limit_switch_busy_erro_sessao_esperando_resposta","limit_switch_menu_dismissed","switched","limit_switch_continue_delivered"]);
    }

    #[tokio::test]
    async fn a_busy_session_is_tried_again_and_the_queue_is_let_go_only_at_the_end() {
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/c",20.0)]);
        fake.reopens.lock().unwrap().push(Reopen::Busy("erro_sessao_trabalhando".into()));
        Switcher::default().handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.log(),vec!["reopen /c","pause","reopen /c","release","continue"]);
        assert_eq!(fake.diary(),vec!["limit_switch_busy_erro_sessao_trabalhando","switched","limit_switch_continue_delivered"]);
    }

    #[tokio::test]
    async fn a_switch_that_does_not_happen_sends_no_continue_note() {
        for outcome in [Reopen::Failed("erro_troca".into()),Reopen::NotRust] {
            let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/c",20.0)]);
            fake.reopens.lock().unwrap().push(outcome);
            Switcher::default().handle(&fake,hit("/a",2000.0)).await;
            assert_eq!(fake.log(),vec!["reopen /c","release"]);
        }
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/c",20.0)]);
        fake.reopens.lock().unwrap().extend((0..BUSY_TRIES).map(|_|Reopen::Busy("erro_sessao_trabalhando".into())));
        Switcher::default().handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.log().last().map(String::as_str),Some("release"));
        assert!(!fake.log().contains(&"continue".to_owned()));
    }

    /// Troca que falhou não marca o aviso como tratado: o mesmo aviso, relido, tenta de novo.
    #[tokio::test]
    async fn a_failed_switch_tries_again_with_the_same_notice() {
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/c",20.0)]);
        fake.reopens.lock().unwrap().push(Reopen::Failed("erro_troca".into()));
        let switcher = Switcher::default();
        switcher.handle(&fake,hit("/a",2000.0)).await;
        switcher.handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.log().iter().filter(|l|*l=="reopen /c").count(),2);
        assert_eq!(fake.diary().last().map(String::as_str),Some("limit_switch_continue_delivered"));
    }

    #[tokio::test]
    async fn a_session_busy_to_the_end_is_not_marked_handled_and_lets_the_queue_go() {
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/c",20.0)]);
        fake.reopens.lock().unwrap().extend((0..BUSY_TRIES).map(|_|Reopen::Busy("erro_sessao_esperando_resposta".into())));
        let switcher = Switcher::default();
        switcher.handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.log().last().map(String::as_str),Some("release"));
        let busy = "limit_switch_busy_erro_sessao_esperando_resposta";
        assert_eq!(fake.diary().iter().filter(|code|*code==busy).count(),BUSY_TRIES,"cada recusa vai ao diário");
        assert_eq!(fake.diary().last().map(String::as_str),Some("erro_sessao_esperando_resposta"));
        // O mesmo limite, quando a sessão voltar a parar, ainda troca.
        switcher.handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.diary().last().map(String::as_str),Some("limit_switch_continue_delivered"));
    }

    #[tokio::test]
    async fn every_ending_lets_the_queue_go() {
        let fake = Fake::new("/a",vec![quota("/a",100.0)]);
        let switcher = Switcher::default();
        switcher.handle(&fake,hit("/a",2000.0)).await;
        switcher.handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.log(),vec!["release","release"],"sem folga e o aviso repetido também soltam a fila");
    }

    #[tokio::test]
    async fn the_session_shows_why_it_stayed_stopped_and_a_switch_clears_it() {
        let problems = |fake:&Fake|std::mem::take(&mut *fake.problems.lock().unwrap());
        let fake = Fake::new("/a",vec![quota("/a",100.0)]);
        Switcher::default().handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(problems(&fake),vec![LimitProblem::NoRoom { resets_at:Some(2000.0) }]);
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/c",20.0)]);
        fake.reopens.lock().unwrap().push(Reopen::Failed("erro_troca".into()));
        Switcher::default().handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(problems(&fake),vec![LimitProblem::Failed { code:"erro_troca".into() }]);
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/c",20.0)]);
        Switcher::default().handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(problems(&fake),vec![LimitProblem::Clear]);
        let fake = Fake::new("/b",vec![quota("/c",20.0)]);
        Switcher::default().handle(&fake,hit("/a",2000.0)).await;
        assert!(problems(&fake).is_empty(),"aviso velho não mexe no estado");
    }

    #[tokio::test]
    async fn a_session_gone_before_the_switch_goes_to_the_diary() {
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/c",20.0)]);
        fake.gone.store(true,std::sync::atomic::Ordering::Relaxed);
        Switcher::default().handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.diary(),vec!["limit_switch_not_rust"]);
        fake.gone.store(false,std::sync::atomic::Ordering::Relaxed);
        fake.reopens.lock().unwrap().push(Reopen::NotRust);
        Switcher::default().handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.diary(),vec!["limit_switch_not_rust","limit_switch_not_rust"]);
    }

    #[tokio::test]
    async fn an_unreadable_quota_is_a_failure_with_its_code_not_no_room() {
        let fake = Fake::new("/a",Vec::new());
        *fake.quotas.lock().unwrap() = Err("quota_read_failed".into());
        Switcher::default().handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.log(),vec!["release"]);
        assert_eq!(fake.diary(),vec!["quota_read_failed"]);
    }

    /// SF5: sem o vigia para receber o aviso, a fila não fica segurada para sempre.
    #[tokio::test]
    async fn a_limit_the_switcher_never_receives_does_not_hold_the_queue() {
        let runtime = crate::runtime::gateway::RuntimeRegistry::new("i".into());
        let (sink,hits) = tokio::sync::mpsc::unbounded_channel();
        runtime.set_limit_sink(sink);
        drop(hits);
        runtime.usage_limit(LimitHit { name:"s1".into(),provider:"claude".into(),account:None,limit:UsageLimit { window:"five_hour".into(),resets_at:None } });
        assert!(!runtime.limit_held("s1"));
    }

    /// RR1: a troca que falhou ou não achou folga não guarda o limite: o próximo turno parado tenta de novo.
    #[tokio::test]
    async fn a_failed_or_roomless_switch_is_tried_again_on_the_next_stop() {
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/c",20.0)]);
        fake.reopens.lock().unwrap().push(Reopen::Failed("erro_troca".into()));
        let switcher = Switcher::default();
        switcher.handle(&fake,hit("/a",2000.0)).await;
        switcher.handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.diary().last().map(String::as_str),Some("limit_switch_continue_delivered"),"{:?}",fake.diary());
        let fake = Fake::new("/a",vec![quota("/a",100.0)]);
        let switcher = Switcher::default();
        switcher.handle(&fake,hit("/a",2000.0)).await;
        *fake.quotas.lock().unwrap() = Ok(vec![quota("/a",100.0),quota("/b",10.0)]);
        switcher.handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.diary(),vec!["limit_switch_no_room","switched","limit_switch_continue_delivered"]);
    }

    /// RR2: a pessoa que trocou de conta durante as tentativas vence; a tentativa seguinte não desfaz a escolha.
    #[tokio::test]
    async fn an_account_chosen_while_the_switch_waits_is_not_undone() {
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/c",20.0)]);
        fake.reopens.lock().unwrap().push(Reopen::Busy("erro_sessao_trabalhando".into()));
        *fake.on_pause.lock().unwrap() = Some("/b".into());
        Switcher::default().handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.log(),vec!["reopen /c","pause","release"]);
    }

    /// A conta que a pessoa escolheu durante a espera bate o limite com o mesmo reset arredondado: troca.
    #[tokio::test]
    async fn the_account_chosen_while_waiting_switches_when_it_hits_the_same_reset() {
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/c",20.0)]);
        fake.reopens.lock().unwrap().push(Reopen::Busy("erro_sessao_trabalhando".into()));
        *fake.on_pause.lock().unwrap() = Some("/b".into());
        let switcher = Switcher::default();
        switcher.handle(&fake,hit("/a",2000.0)).await;
        *fake.quotas.lock().unwrap() = Ok(vec![quota("/a",100.0),quota("/b",100.0),quota("/c",20.0)]);
        switcher.handle(&fake,hit("/b",2000.0)).await;
        assert_eq!(fake.diary().last().map(String::as_str),Some("limit_switch_continue_delivered"),"{:?}",fake.diary());
    }

    #[test]
    fn engine_and_other_providers_stay() {
        let spent = Spent::default();
        let (cat,quotas) = (catalog(&["/a","/b"]),[quota("/a",10.0),quota("/b",10.0)]);
        let engine = Account::Engine { name:"kimi".into(),account:None,binding:None,config_dir:None,context_window:None,context_window_unknown:false };
        assert_eq!(decide(&spec(engine),"/a",&cat,&quotas,&spent,1000.0),Decision::Stay("limit_switch_engine"));
        let mut codex = spec(claude("/a"));
        codex.provider = AgentProvider::Codex;
        assert_eq!(decide(&codex,"/a",&cat,&quotas,&spent,1000.0),Decision::Stay("limit_switch_not_claude"));
    }

    #[test]
    fn spent_supports_prefixed_keys_legacy_claude_keys_and_session_open_compat() {
        let dir = tempfile::tempdir().expect("tempdir");
        let claude_dir = dir.path().join(".claude-a");
        std::fs::create_dir_all(&claude_dir).expect("mkdir");
        let claude_real = resolved_path(&claude_dir.to_string_lossy());
        let credentials = claude_dir.join(".credentials.json");
        std::fs::write(&credentials, r#"{"claudeAiOauth":{"accessToken":"tok","refreshToken":"ref"}}"#).expect("write");
        let written = relogin_at(&claude_real).expect("relogin_at");

        let file = dir.path().join("limit-spent.json");
        let spent = Spent::at(file.clone());
        spent.mark_limit(&format!("claude:{claude_real}"), 5000.0, 1000.0, "five_hour");
        spent.mark_limit("codex:/cx-a", 5000.0, 1000.0, "5h");
        spent.mark_limit("antigravity:/ag-a", 5000.0, 1000.0, "antigravity");
        spent.mark_limit("kimi:managed:kimi-code", 5000.0, 1000.0, "kimi");

        let reloaded = read_spent(&file);
        assert!(reloaded.contains_key(&format!("claude:{claude_real}")), "chave canônica Claude: {:?}", reloaded.keys().collect::<Vec<_>>());
        assert!(reloaded.contains_key(&format!("codex:{}", resolved_path("/cx-a"))));
        assert!(reloaded.contains_key(&format!("antigravity:{}", resolved_path("/ag-a"))));
        assert!(reloaded.contains_key("kimi:managed:kimi-code"));

        // `expose_claude_paths` expõe também a chave sem prefixo para o `session_open`.
        let exposed = expose_claude_paths(reloaded.clone());
        assert!(exposed.contains_key(&claude_real), "session_open precisa achar sob o caminho sem prefixo: {:?}", exposed.keys().collect::<Vec<_>>());
        assert!(exposed.contains_key(&format!("claude:{claude_real}")));

        // `without_relogged` libera login refeito em `claude:<path>`, mas preserva `codex:` / `antigravity:` / `kimi:`.
        let mut login_map = SpentAccounts::new();
        let refused = written - 1.0;
        let mark = SpentMark::Recorded { until: refused + LOGIN_SPENT_S, at: None, login: Some(refused) };
        login_map.insert(format!("claude:{claude_real}"), mark);
        login_map.insert("codex:/cx-a".into(), mark);
        login_map.insert("antigravity:/ag-a".into(), mark);
        login_map.insert("kimi:managed:kimi-code".into(), mark);
        let filtered = without_relogged(login_map);
        assert!(!filtered.contains_key(&format!("claude:{claude_real}")), "claude:<path> relogado deve sair");
        assert!(filtered.contains_key("codex:/cx-a"), "codex: não deve chamar claude_refresh");
        assert!(filtered.contains_key("antigravity:/ag-a"), "antigravity: não deve chamar claude_refresh");
        assert!(filtered.contains_key("kimi:managed:kimi-code"), "kimi: não deve chamar claude_refresh");

        // Arquivo legado sem prefixo continua sendo lido como Claude canônico.
        let legacy_file = dir.path().join("legacy-spent.json");
        std::fs::write(&legacy_file, json!({ claude_real.clone(): 6000.0 }).to_string()).expect("legacy");
        let legacy_read = read_spent(&legacy_file);
        assert!(legacy_read.contains_key(&format!("claude:{claude_real}")), "legado vira claude:<real>: {:?}", legacy_read.keys().collect::<Vec<_>>());
    }

    fn entry(credential_id: &str, harness: hangar_limit_switch::Harness, label: &str, logged_in: bool) -> AccountEntry {
        AccountEntry { credential_id: credential_id.into(), harness, label: label.into(), logged_in }
    }

    fn provider_quota(id: &str, provider: &str, pct: f64) -> Value {
        json!({"provedor": provider, "id": id, "label": id, "estado": "lida", "janelas": [{"pct": pct}]})
    }

    #[tokio::test]
    async fn multi_harness_disabled_config_stays_without_switching() {
        let fake = Fake::new("/a", vec![quota("/a", 100.0), quota("/c", 10.0)]);
        fake.config.lock().unwrap().enabled = false;
        let switcher = Switcher::default();
        switcher.handle(&fake, hit("/a", 2000.0)).await;
        assert_eq!(fake.log(), vec!["release"]);
        assert_eq!(fake.diary(), vec!["limit_switch_disabled"]);
        assert!(switcher.spent.is_spent("/a", 1500.0), "desligada, a conta que bateu o limite fica gasta para as sessões novas");
    }

    /// A sessão da bancada para no limite e no login recusado: nada reabre, nenhuma conta troca e nenhum "continue" sai.
    #[tokio::test]
    async fn a_bench_session_stays_at_the_limit_and_at_a_refused_login() {
        for env in [crate::session_open::BenchEnv::Clean, crate::session_open::BenchEnv::User, crate::session_open::BenchEnv::UserNoMemory] {
            let fake = Fake::new("/a", vec![quota("/a", 100.0), quota("/c", 10.0)]);
            fake.spec.lock().unwrap().bench_env = Some(env);
            let switcher = Switcher::default();
            switcher.handle(&fake, hit("/a", 2000.0)).await;
            assert_eq!(fake.log(), vec!["release"], "{env:?}");
            assert_eq!(fake.diary(), vec!["limit_switch_bench"], "{env:?}");
            assert!(switcher.spent.is_spent("/a", 1500.0), "a conta segue gasta para as outras sessões");
            assert_eq!(fake.spec.lock().unwrap().account, claude("/a"));
            Switcher::default().handle_auth(&fake, refused("/a")).await;
            assert_eq!(fake.log(), vec!["release", "release"], "nem a reabertura na mesma conta: {env:?}");
            assert_eq!(fake.problems.lock().unwrap().last(), Some(&LimitProblem::LoginLost { code: "limit_switch_bench".into() }));
        }
    }

    #[tokio::test]
    async fn multi_harness_claude_falls_back_to_antigravity_with_on_demand_refresh_and_defaults() {
        use hangar_limit_switch::Harness;
        let fake = Fake::new("/a", vec![
            quota("/a", 100.0),
            provider_quota("antigravity:/agy-default", "antigravity", 15.0),
        ]);
        *fake.custom_accounts.lock().unwrap() = Some(vec![
            entry("claude:/a", Harness::Claude, "a", true),
            entry("antigravity:/agy-default", Harness::Antigravity, "Google (padrão)", true),
        ]);
        fake.defaults.lock().unwrap().insert(Harness::Antigravity, (Some("gemini-4-neon-high".into()), None));

        Switcher::default().handle(&fake, hit("/a", 2000.0)).await;
        assert_eq!(
            fake.log(),
            vec![
                "refresh_agy",
                "transfer antigravity:/agy-default model=gemini-4-neon-high effort=-",
                "release",
                "continue",
            ]
        );
    }

    #[tokio::test]
    async fn multi_harness_antigravity_to_codex_and_codex_to_codex_and_codex_to_kimi() {
        use hangar_limit_switch::Harness;

        // Antigravity -> Codex
        let fake = Fake::new("/agy-default", vec![
            provider_quota("antigravity:/agy-default", "antigravity", 100.0),
            provider_quota("codex:/codex-default", "codex", 30.0),
        ]);
        {
            let mut s = fake.spec.lock().unwrap();
            s.provider = AgentProvider::Antigravity;
            s.account = Account::Claude { config_dir: "/agy-default".into() };
        }
        *fake.custom_accounts.lock().unwrap() = Some(vec![
            entry("antigravity:/agy-default", Harness::Antigravity, "Google", true),
            entry("codex:/codex-default", Harness::Codex, "default", true),
        ]);
        fake.defaults.lock().unwrap().insert(Harness::Codex, (Some("gpt-5.4".into()), Some("high".into())));
        let agy_hit = LimitHit {
            name: "s".into(),
            provider: "antigravity".into(),
            account: Some("antigravity:/agy-default".into()),
            limit: UsageLimit { window: "antigravity".into(), resets_at: Some(2000.0) },
        };
        Switcher::default().handle(&fake, agy_hit).await;
        assert_eq!(fake.log(), vec!["transfer codex:/codex-default model=gpt-5.4 effort=high", "release", "continue"]);

        // Codex -> Codex (mesmo harness, via transfer)
        let fake = Fake::new("/codex-a", vec![
            provider_quota("codex:/codex-a", "codex", 100.0),
            provider_quota("codex:/codex-b", "codex", 25.0),
            provider_quota("kimi:managed:kimi-code", "kimi", 5.0),
        ]);
        {
            let mut s = fake.spec.lock().unwrap();
            s.provider = AgentProvider::Codex;
            s.account = Account::Codex { account_id: "a".into() };
        }
        *fake.custom_accounts.lock().unwrap() = Some(vec![
            entry("codex:/codex-a", Harness::Codex, "a", true),
            entry("codex:/codex-b", Harness::Codex, "b", true),
            entry("kimi:managed:kimi-code", Harness::Kimi, "kimi", true),
        ]);
        let make_cx_hit = || LimitHit {
            name: "s".into(),
            provider: "codex".into(),
            account: Some("a".into()),
            limit: UsageLimit { window: "5h".into(), resets_at: Some(2000.0) },
        };
        Switcher::default().handle(&fake, make_cx_hit()).await;
        assert_eq!(fake.log(), vec!["transfer codex:/codex-b model=- effort=-", "release", "continue"]);

        // Codex -> Kimi (sem cota lida no Kimi, usado como reserva!)
        let fake = Fake::new("/codex-a", vec![
            provider_quota("codex:/codex-a", "codex", 100.0),
        ]);
        {
            let mut s = fake.spec.lock().unwrap();
            s.provider = AgentProvider::Codex;
            s.account = Account::Codex { account_id: "a".into() };
        }
        *fake.custom_accounts.lock().unwrap() = Some(vec![
            entry("codex:/codex-a", Harness::Codex, "a", true),
            entry("kimi:managed:kimi-code", Harness::Kimi, "kimi", true),
        ]);
        Switcher::default().handle(&fake, make_cx_hit()).await;
        assert_eq!(fake.log(), vec!["transfer kimi:managed:kimi-code model=- effort=-", "release", "continue"]);
    }

    #[tokio::test]
    async fn multi_harness_respects_custom_order_disabled_accounts_and_allow_cross_harness_false() {
        use hangar_limit_switch::Harness;

        // Ordem customizada (Kimi antes de Antigravity) e conta desabilitada.
        let fake = Fake::new("/a", vec![
            quota("/a", 100.0),
            quota("/b", 10.0),
            provider_quota("antigravity:/agy-default", "antigravity", 10.0),
            provider_quota("kimi:managed:kimi-code", "kimi", 50.0),
        ]);
        {
            let mut cfg = fake.config.lock().unwrap();
            cfg.disabled_accounts = vec!["claude:/b".into()];
            cfg.harness_order = vec![Harness::Kimi, Harness::Antigravity, Harness::Codex, Harness::Claude];
        }
        *fake.custom_accounts.lock().unwrap() = Some(vec![
            entry("claude:/a", Harness::Claude, "a", true),
            entry("claude:/b", Harness::Claude, "b", true),
            entry("antigravity:/agy-default", Harness::Antigravity, "Google", true),
            entry("kimi:managed:kimi-code", Harness::Kimi, "kimi", true),
        ]);
        Switcher::default().handle(&fake, hit("/a", 2000.0)).await;
        assert!(
            fake.log().iter().any(|l| l.starts_with("transfer kimi:managed:kimi-code")),
            "esperava pular claude:/b desabilitada e escolher kimi pela ordem customizada: {:?}",
            fake.log()
        );

        // allow_cross_harness = false impede saltar do Claude para Antigravity.
        let fake = Fake::new("/a", vec![
            quota("/a", 100.0),
            provider_quota("antigravity:/agy-default", "antigravity", 10.0),
        ]);
        fake.config.lock().unwrap().allow_cross_harness = false;
        *fake.custom_accounts.lock().unwrap() = Some(vec![
            entry("claude:/a", Harness::Claude, "a", true),
            entry("antigravity:/agy-default", Harness::Antigravity, "Google", true),
        ]);
        Switcher::default().handle(&fake, hit("/a", 2000.0)).await;
        assert_eq!(fake.log(), vec!["release"]);
        assert_eq!(*fake.problems.lock().unwrap(), vec![LimitProblem::NoRoom { resets_at: Some(2000.0) }]);
    }

    #[tokio::test]
    async fn the_owner_order_picks_the_target_before_the_most_room() {
        use hangar_limit_switch::Harness;
        let pinned = |mut row: Value, pin: u32| { row["pin"] = json!(pin); row };

        let fake = Fake::new("/a", vec![quota("/a", 100.0), quota("/b", 10.0), pinned(quota("/c", 60.0), 1)]);
        *fake.custom_accounts.lock().unwrap() = Some(vec![
            entry("claude:/a", Harness::Claude, "a", true),
            entry("claude:/b", Harness::Claude, "b", true),
            entry("claude:/c", Harness::Claude, "c", true),
        ]);
        Switcher::default().handle(&fake, hit("/a", 2000.0)).await;
        assert!(fake.log().contains(&"reopen /c".to_owned()), "{:?}", fake.log());

        let fake = Fake::new("/codex-a", vec![
            provider_quota("codex:/codex-a", "codex", 100.0),
            provider_quota("codex:/codex-b", "codex", 10.0),
            pinned(provider_quota("codex:/codex-c", "codex", 60.0), 1),
        ]);
        {
            let mut spec = fake.spec.lock().unwrap();
            spec.provider = AgentProvider::Codex;
            spec.account = Account::Codex { account_id: "a".into() };
        }
        *fake.custom_accounts.lock().unwrap() = Some(vec![
            entry("codex:/codex-a", Harness::Codex, "a", true),
            entry("codex:/codex-b", Harness::Codex, "b", true),
            entry("codex:/codex-c", Harness::Codex, "c", true),
        ]);
        let codex_hit = LimitHit { name: "s".into(), provider: "codex".into(), account: Some("a".into()),
            limit: UsageLimit { window: "5h".into(), resets_at: Some(2000.0) } };
        Switcher::default().handle(&fake, codex_hit).await;
        assert!(fake.log().iter().any(|line| line.starts_with("transfer codex:/codex-c")), "{:?}", fake.log());
    }

    /// O login recusado se resolve com /login na mesma conta; outro agente levaria a conversa para longe da original.
    #[tokio::test]
    async fn a_refused_login_never_moves_the_session_to_another_agent() {
        use hangar_limit_switch::Harness;
        let fake = Fake::new("/a", vec![quota("/a", 10.0), provider_quota("codex:/codex-default", "codex", 5.0)]);
        fake.no_login.lock().unwrap().push("/a".into());
        *fake.custom_accounts.lock().unwrap() = Some(vec![
            entry("claude:/a", Harness::Claude, "a", false),
            entry("codex:/codex-default", Harness::Codex, "Codex", true),
        ]);
        Switcher::default().handle_auth(&fake, refused("/a")).await;
        assert_eq!(fake.log(), vec!["release"], "nada reabre nem transfere");
        assert_eq!(fake.diary(), vec!["limit_switch_no_room"]);
        assert_eq!(*fake.problems.lock().unwrap(), vec![LimitProblem::LoginLost { code: "limit_switch_no_room".into() }]);
    }

    #[tokio::test]
    async fn a_limit_that_moves_the_session_to_another_agent_has_its_own_diary_code() {
        use hangar_limit_switch::Harness;
        let fake = Fake::new("/a", vec![quota("/a", 100.0), provider_quota("codex:/codex-default", "codex", 10.0)]);
        *fake.custom_accounts.lock().unwrap() = Some(vec![
            entry("claude:/a", Harness::Claude, "a", true),
            entry("codex:/codex-default", Harness::Codex, "Codex", true),
        ]);
        Switcher::default().handle(&fake, hit("/a", 2000.0)).await;
        assert_eq!(fake.log(), vec!["transfer codex:/codex-default model=- effort=-", "release", "continue"]);
        assert_eq!(fake.diary(), vec!["transferred", "limit_switch_continue_delivered"]);
    }

    #[test]
    fn transcript_turn_auto_respects_provider_for_codex_antigravity_and_kimi() {
        let dir = tempfile::tempdir().expect("tempdir");

        // Antigravity: USER_INPUT da pessoa -> Some(false)
        let agy_path = dir.path().join("agy.jsonl");
        std::fs::write(
            &agy_path,
            "{\"step_index\":0,\"type\":\"USER_INPUT\",\"status\":\"DONE\",\"content\":\"<USER_REQUEST>\\noi pessoa\\n</USER_REQUEST>\"}\n",
        )
        .expect("write agy");
        assert_eq!(
            transcript_turn_auto(crate::transcript::Provider::Antigravity, &agy_path),
            Some(false),
            "Antigravity deve ler USER_INPUT usando Provider::Antigravity"
        );

        // Codex: response_item user message -> Some(false)
        let codex_path = dir.path().join("codex.jsonl");
        std::fs::write(
            &codex_path,
            "{\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"oi codex\"}]}}\n",
        )
        .expect("write codex");
        assert_eq!(
            transcript_turn_auto(crate::transcript::Provider::Codex, &codex_path),
            Some(false),
            "Codex deve ler turno usando Provider::Codex"
        );

        // Kimi: context.append_message user com CONTINUE -> Some(true)
        let kimi_path = dir.path().join("kimi.jsonl");
        std::fs::write(
            &kimi_path,
            format!(
                "{}\n",
                json!({
                    "type": "context.append_message",
                    "agentId": "main",
                    "message": {
                        "id": "m1",
                        "role": "user",
                        "origin": {"kind": "user"},
                        "content": [{"type": "text", "text": CONTINUE}]
                    }
                })
            ),
        )
        .expect("write kimi");
        assert_eq!(
            transcript_turn_auto(crate::transcript::Provider::Kimi, &kimi_path),
            Some(true),
            "Kimi deve ler turno usando Provider::Kimi"
        );
    }

    #[test]
    fn turn_auto_continued_strips_inline_dossier_before_checking_continue() {
        let event = hangar_api::chat::ChatEvent {
            kind: hangar_api::chat::ChatKind::UserMsg,
            text: Some(format!(
                "<hangar-handoff-context from=\"claude\" transfer_id=\"t1\">\nResumo da conversa.\n</hangar-handoff-context>\n\n{CONTINUE}"
            )),
            ..hangar_api::chat::ChatEvent::default()
        };
        assert_eq!(
            turn_auto_continued(&[event]),
            Some(true),
            "UserMsg com dossiê inline + CONTINUE deve ser reconhecida como auto-continue"
        );
    }

    #[tokio::test]
    async fn same_harness_claude_switch_skips_antigravity_on_demand_refresh() {
        use hangar_limit_switch::Harness;
        let fake = Fake::new("/a", vec![
            quota("/a", 100.0),
            quota("/b", 20.0),
            provider_quota("antigravity:/agy-default", "antigravity", 10.0),
        ]);
        *fake.custom_accounts.lock().unwrap() = Some(vec![
            entry("claude:/a", Harness::Claude, "a", true),
            entry("claude:/b", Harness::Claude, "b", true),
            entry("antigravity:/agy-default", Harness::Antigravity, "Google", true),
        ]);
        Switcher::default().handle(&fake, hit("/a", 2000.0)).await;
        assert!(
            !fake.log().iter().any(|l| l == "refresh_agy"),
            "troca Claude -> Claude com folga não deve disparar refresh sob demanda do Antigravity: {:?}",
            fake.log()
        );
        assert!(fake.log().iter().any(|l| l.starts_with("reopen /b")));
    }

    #[tokio::test]
    async fn harness_defaults_normalizes_off_effort_omits_kimi_and_retries_invalid_model_choice() {
        use hangar_limit_switch::Harness;

        assert_eq!(
            normalize_harness_defaults(Harness::Codex, "gpt-5.4".into(), "off".into()),
            (Some("gpt-5.4".into()), None),
            "effort=off precisa virar None para não ser rejeitado por Request::valid()"
        );
        assert_eq!(
            normalize_harness_defaults(Harness::Claude, "claude-opus-4-6".into(), "OFF".into()),
            (Some("claude-opus-4-6".into()), None),
        );
        assert_eq!(
            normalize_harness_defaults(Harness::Kimi, "kimi-code/k3".into(), "high".into()),
            (Some("kimi-code/k3".into()), None),
            "Kimi não aceita effort na transferência"
        );
        assert_eq!(
            normalize_harness_defaults(Harness::Codex, "gpt-5.4".into(), "high".into()),
            (Some("gpt-5.4".into()), Some("high".into())),
        );

        let calls = std::sync::Mutex::new(Vec::<(Option<String>, Option<String>)>::new());
        let ok = transfer_with_fallback(
            Some("modelo-antigo".into()),
            Some("high".into()),
            |m, e| {
                calls.lock().unwrap().push((m.clone(), e.clone()));
                async move {
                    if m.is_some() || e.is_some() {
                        Err(hangar_conversation_transfer::TransferError::new(
                            "session_transfer_invalid_model_choice",
                        ))
                    } else {
                        Ok(json!({"ok": true}))
                    }
                }
            },
        )
        .await;
        assert!(ok.is_ok(), "deve tentar uma vez com (None, None) quando o padrão salvo for inválido");
        assert_eq!(
            *calls.lock().unwrap(),
            vec![
                (Some("modelo-antigo".into()), Some("high".into())),
                (None, None),
            ]
        );

        // Erro diferente de session_transfer_invalid_model_choice não repete.
        let calls_other = std::sync::Mutex::new(0usize);
        let err = transfer_with_fallback(
            Some("gpt-5.4".into()),
            None,
            |_m, _e| {
                *calls_other.lock().unwrap() += 1;
                async {
                    Err(hangar_conversation_transfer::TransferError::new("session_transfer_account_full"))
                }
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, "session_transfer_account_full");
        assert_eq!(*calls_other.lock().unwrap(), 1);
    }

    #[test]
    fn resolve_kimi_credential_id_prefers_wire_alias_then_spec_model_then_default() {
        let dir = tempfile::tempdir().unwrap();
        let kimi_dir = dir.path().join(".kimi-code");
        std::fs::create_dir_all(&kimi_dir).unwrap();
        std::fs::write(
            kimi_dir.join("config.toml"),
            concat!(
                "default_model = \"kimi-code/default\"\n",
                "[providers.\"managed:kimi-code\"]\n",
                "base_url = \"http://127.0.0.1:1/coding/v1\"\n",
                "[providers.\"custom:openrouter\"]\n",
                "base_url = \"http://127.0.0.1:2/v1\"\n",
                "[models.\"kimi-code/default\"]\n",
                "provider = \"managed:kimi-code\"\n",
                "[models.\"custom/alt\"]\n",
                "provider = \"custom:openrouter\"\n",
            ),
        )
        .unwrap();
        let home_str = dir.path().to_string_lossy().into_owned();
        let env = crate::accounts::environment::AccountEnvironment::from_pairs([
            ("HOME", home_str.as_str()),
            ("USERPROFILE", home_str.as_str()),
        ]);
        let wire = dir.path().join("wire.jsonl");
        std::fs::write(
            &wire,
            "{\"type\":\"profile.bind\",\"agentId\":\"main\",\"modelAlias\":\"custom/alt\"}\n",
        )
        .unwrap();

        // 1. Alias no wire.jsonl vence spec.model e default_model.
        assert_eq!(
            resolve_kimi_credential_id(&env, Some("kimi-code/default"), Some(&wire)),
            "kimi:custom:openrouter"
        );
        // 2. Sem wire.jsonl, spec.model vence default_model.
        assert_eq!(
            resolve_kimi_credential_id(&env, Some("custom/alt"), None),
            "kimi:custom:openrouter"
        );
        // 3. Sem wire.jsonl nem spec.model, cai em default_model.
        assert_eq!(
            resolve_kimi_credential_id(&env, None, None),
            "kimi:managed:kimi-code"
        );
    }

    #[test]
    fn kimi_alias_for_picks_an_alias_of_the_target_provider() {
        let dir = tempfile::tempdir().unwrap();
        let kimi_dir = dir.path().join(".kimi-code");
        std::fs::create_dir_all(&kimi_dir).unwrap();
        std::fs::write(
            kimi_dir.join("config.toml"),
            concat!(
                "default_model = \"kimi-code/default\"\n",
                "[models.\"kimi-code/default\"]\n",
                "provider = \"managed:kimi-code\"\n",
                "[models.\"custom/alt\"]\n",
                "provider = \"custom:openrouter\"\n",
            ),
        )
        .unwrap();
        let home_str = dir.path().to_string_lossy().into_owned();
        let env = crate::accounts::environment::AccountEnvironment::from_pairs([
            ("HOME", home_str.as_str()),
            ("USERPROFILE", home_str.as_str()),
        ]);

        assert_eq!(
            kimi_alias_for(&env, "kimi:custom:openrouter", Some("kimi-code/default")).as_deref(),
            Some("custom/alt"),
            "o padrão salvo de outro provedor reabriria no provedor esgotado"
        );
        assert_eq!(kimi_alias_for(&env, "kimi:custom:openrouter", Some("custom/alt")).as_deref(), Some("custom/alt"));
        assert_eq!(kimi_alias_for(&env, "kimi:managed:kimi-code", None).as_deref(), Some("kimi-code/default"));
        assert_eq!(kimi_alias_for(&env, "kimi:managed:outro", None), None);
    }

    #[tokio::test]
    async fn handle_auth_disabled_shows_login_lost_problem() {
        let fake = Fake::new("/a", vec![quota("/a", 10.0), quota("/b", 20.0)]);
        fake.no_login.lock().unwrap().push("/a".to_owned());
        fake.config.lock().unwrap().enabled = false;
        Switcher::default().handle_auth(&fake, refused("/a")).await;
        assert_eq!(fake.log(), vec!["release"]);
        assert_eq!(
            *fake.problems.lock().unwrap(),
            vec![LimitProblem::LoginLost { code: "limit_switch_disabled".into() }]
        );
    }

    /// A conta escolhida pelo `/conta` enquanto a troca lia o catálogo vence já na primeira tentativa.
    #[tokio::test]
    async fn an_account_chosen_before_the_first_attempt_is_not_undone() {
        let fake = Fake::new("/a",vec![quota("/a",100.0),quota("/c",20.0)]);
        *fake.on_accounts.lock().unwrap() = Some("/b".into());
        Switcher::default().handle(&fake,hit("/a",2000.0)).await;
        assert_eq!(fake.log(),vec!["release"],"nada reabre na conta escolhida pela pessoa");
        assert_eq!(fake.diary(),vec!["limit_switch_stale"]);
    }

    /// Marca que a leitura nova libera não veta a releitura do Antigravity; marca de login recusado, que só vence
    /// no prazo, segue sem releitura.
    #[tokio::test]
    async fn a_recoverable_antigravity_mark_still_refreshes_its_quota() {
        use hangar_limit_switch::Harness;
        let agy = |ts:f64| { let mut row = provider_quota("antigravity:/agy-default","antigravity",10.0); row["ts"] = json!(ts); row };
        let accounts = vec![
            entry("claude:/a", Harness::Claude, "a", true),
            entry("antigravity:/agy-default", Harness::Antigravity, "Google", true),
        ];
        let fake = Fake::new("/a", vec![quota("/a", 100.0), agy(400.0)]);
        *fake.custom_accounts.lock().unwrap() = Some(accounts.clone());
        *fake.refreshed_quotas.lock().unwrap() = Some(vec![quota("/a", 100.0), agy(900.0)]);
        let switcher = Switcher::default();
        switcher.spent.mark_limit("antigravity:/agy-default", 5000.0, 500.0, "antigravity");
        switcher.handle(&fake, hit("/a", 2000.0)).await;
        assert_eq!(
            fake.log(),
            vec!["refresh_agy", "transfer antigravity:/agy-default model=- effort=-", "release", "continue"]
        );

        let fake = Fake::new("/a", vec![quota("/a", 100.0), agy(900.0)]);
        *fake.custom_accounts.lock().unwrap() = Some(accounts);
        let switcher = Switcher::default();
        switcher.spent.mark("antigravity:/agy-default", 5000.0, 500.0);
        switcher.handle(&fake, hit("/a", 2000.0)).await;
        assert_eq!(fake.log(), vec!["release"], "login recusado não volta com a cota relida");
    }

    /// Configuração que existe e não se lê pode guardar "desligada": a conta fica gasta e nada troca.
    #[tokio::test]
    async fn an_unreadable_config_marks_the_account_spent_and_never_switches() {
        let fake = Fake::new("/a", vec![quota("/a", 100.0), quota("/c", 10.0)]);
        fake.config_unreadable.store(true, std::sync::atomic::Ordering::Relaxed);
        let switcher = Switcher::default();
        switcher.handle(&fake, hit("/a", 2000.0)).await;
        assert_eq!(fake.log(), vec!["release"]);
        assert_eq!(fake.diary(), vec!["limit_switch_config_unreadable"]);
        assert!(switcher.spent.is_spent("/a", 1500.0), "a conta que bateu o limite fica gasta para as sessões novas");
        // Lida de novo, o mesmo aviso troca.
        fake.config_unreadable.store(false, std::sync::atomic::Ordering::Relaxed);
        switcher.handle(&fake, hit("/a", 2000.0)).await;
        assert!(fake.log().iter().any(|line| line == "reopen /c"), "{:?}", fake.log());

        let fake = Fake::new("/a", vec![quota("/a", 10.0), quota("/b", 20.0)]);
        fake.no_login.lock().unwrap().push("/a".to_owned());
        fake.config_unreadable.store(true, std::sync::atomic::Ordering::Relaxed);
        Switcher::default().handle_auth(&fake, refused("/a")).await;
        assert_eq!(fake.log(), vec!["release"]);
        assert_eq!(
            *fake.problems.lock().unwrap(),
            vec![LimitProblem::LoginLost { code: "limit_switch_config_unreadable".into() }]
        );
    }
}
