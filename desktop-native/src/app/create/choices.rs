//! As escolhas finas do diálogo: modelo, esforço e permissão pelo catálogo global, motor, subagentes e Jev, a cota de cada
//! conta, criar e apagar conta Claude e o contexto estendido do Codex (`CreateSessionSheet.svelte`, `CodexContextControl.svelte`).
//! Toda escolha gravada saiu de uma leitura do servidor; leitura que falhou deixa o campo no padrão, nunca num valor inventado.
use super::*;
use gpui_kit::component::{checkbox::Checkbox, switch::Switch};

/// Os níveis de esforço fechados de cada provider, os do backend (`model_args.py`). O Kimi não tem nível; no Codex e no OpenCode vem por modelo.
pub(in crate::app) const CLAUDE_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
pub(in crate::app) const PI_EFFORTS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

/// Os níveis fechados do agente; `None` no Codex e no OpenCode, cujos níveis vêm do modelo. O Kimi e o Antigravity não escolhem nível
/// na abertura (o esforço do Antigravity mora no id do modelo).
pub(in crate::app) fn fixed_levels(provider: &str) -> Option<&'static [&'static str]> {
    match provider {
        "codex" | "opencode" => None,
        "claude" => Some(&CLAUDE_EFFORTS),
        "pi" | "omp" => Some(&PI_EFFORTS),
        _ => Some(&[]),
    }
}
pub(in crate::app) const PERMISSIONS: [&str; 6] = ["acceptEdits", "auto", "bypassPermissions", "manual", "dontAsk", "plan"];
pub(in crate::app) const CODEX_PERMISSIONS: [&str; 3] = ["Ask for approval", "Approve for me", "Full Access"];
const OPENCODE_PERMISSIONS: [&str; 4] = ["manual", "acceptEdits", "plan", "bypassPermissions"];

/// O nome do modo como o seletor da conversa mostra; o do Codex já vem escrito, e o vazio é o padrão da conta (no OpenCode,
/// quando o servidor não diz o modo, as regras dele).
fn permission_label(mode: &str, provider: &str) -> String {
    if mode.is_empty() { tr(if provider == "opencode" { "create_permission_default_opencode" } else { "create_permission_default" }) }
    else if provider == "kimi" { tr(&format!("kimi_mode_{mode}")) }
    else if PERMISSIONS.contains(&mode) { tr(&format!("mode_{mode}")) }
    else { mode.to_owned() }
}
/// Faixas da cota, as da `QuotaStrip` do web: âmbar acima de 80%, vermelho acima de 90%.
const QUOTA_WARN: f64 = 80.;
const QUOTA_FULL: f64 = 90.;

/// Qual gravação o "Em todas as minhas máquinas" repete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum SpreadOf { Default, Context }

/// O resultado numa máquina: `Old` = servidor sem a rota (404); `Absent` = o motor ou o Codex não existe nela.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Applied { Pending, Ok, Offline, Old, Absent, Failed(String) }

/// A gravação a repetir: o padrão do harness (escopo, valor, espelho do Claude e o motor que precisa existir lá) ou o 1M.
#[derive(Clone, Debug)]
enum SpreadWrite {
    Default { scope: Vec<(&'static str, String)>, value: Option<(String, String, String)>, mirror: bool, engine: Option<String> },
    Context(bool),
}

/// "Em todas as minhas máquinas": marcado, a última gravação e o resultado de cada outra máquina (chave, nome, resultado).
/// Sem fila durável: quem não respondeu é tentado de novo pela tela.
#[derive(Default)]
pub(in crate::app) struct Spread { on: bool, seq: u64, write: Option<SpreadWrite>, results: Vec<(String, String, Applied)> }

/// `Ok(false)` = o alvo não existe na máquina. Sem status HTTP o pedido não chegou a uma resposta.
fn applied(result: Result<bool, Failure>) -> Applied {
    match result {
        Ok(true) => Applied::Ok,
        Ok(false) => Applied::Absent,
        Err(error) if error.status == Some(404) => Applied::Old,
        Err(error) if error.status.is_none() => Applied::Offline,
        Err(error) => Applied::Failed(Hangar::fetch_failure(&error)),
    }
}

/// Codex instalado, pela lista de `/api/harness`.
fn has_codex(harness: &Value) -> bool {
    harness.as_array().is_some_and(|list| list.iter().any(|cli| cli.get("id").and_then(Value::as_str) == Some("codex")
        && cli.get("instalado").and_then(Value::as_bool) == Some(true)))
}

/// Motor de mesmo nome em `/api/engines`.
fn has_engine(engines: &Value, name: &str) -> bool { engines.get("motores").and_then(|m| m.get(name)).is_some() }

/// Conta de proxy do motor naquela máquina: id de conta é local, gravar sem ela deixaria um padrão morto.
fn has_engine_account(engines: &Value, name: &str, account: &str) -> bool {
    engines.get("motores").and_then(|m| m.get(name)).and_then(|m| serde_json::from_value::<Motor>(m.clone()).ok())
        .is_some_and(|m| engine_account_ready(&m, account) && m.cliproxy_accounts.is_some())
}

/// Repete a gravação numa máquina; `Ok(false)` quando o alvo dela não existe ali.
async fn spread_one(api: Api, write: SpreadWrite) -> Result<bool, Failure> {
    match write {
        SpreadWrite::Context(on) => {
            if !has_codex(&api.server_read(&["harness"], &[], 30).await?) { return Ok(false); }
            api.server_send(reqwest::Method::POST, &["harness", "codex", "opcoes"], Some(json!({"contexto_estendido": on})), 8).await?;
        }
        SpreadWrite::Default { scope, value, mirror, engine } => {
            if let Some(engine) = engine {
                let engines = api.server_read(&["engines"], &[], 15).await?;
                let account = scope.iter().find(|(k, _)| *k == "engine_account").map(|(_, v)| v.as_str()).filter(|a| !a.is_empty());
                if !has_engine(&engines, &engine) || account.is_some_and(|a| !has_engine_account(&engines, &engine, a)) { return Ok(false); }
            }
            let scope: Vec<_> = scope.iter().map(|(k, v)| (*k, v.as_str())).collect();
            api.save_session_default(&scope, value.clone(), false).await?;
            if let Some((model, effort, permission)) = value.filter(|_| mirror) {
                api.server_send(reqwest::Method::POST, &["claude", "defaults"],
                    Some(json!({"model": model, "effort": effort, "permission": permission})), 10).await?;
            }
        }
    }
    Ok(true)
}

#[derive(Clone, Debug, Deserialize)]
pub(in crate::app) struct ModelOption {
    pub(in crate::app) id: String,
    name: Option<String>,
    provider: Option<String>,
    context_length: Option<f64>,
    context: Option<String>,
    vision: Option<bool>,
    images: Option<bool>,
    #[serde(default)] pub(in crate::app) efforts: Vec<String>,
    #[serde(default)] service_tiers: Vec<Value>,
    #[serde(default, rename = "supports_fast")] fast: bool,
    /// Motor no proxy: o servidor já conferiu a conta fixa (Pro ou Pro Max) e a regra do proxy.
    #[serde(default, rename = "supports_ultrafast")] ultrafast: bool,
    /// Só o OpenCode manda: o nome do provedor do modelo e se ele é de graça.
    provider_name: Option<String>,
    #[serde(default)] free: bool,
    offer: Option<hangar_api::agent_models::ModelOffer>,
}

impl ModelOption {
    fn offers(&self, id: &str) -> bool {
        self.service_tiers.iter().any(|tier| tier.get("id").and_then(Value::as_str) == Some(id)
            && tier.get("hidden").and_then(Value::as_bool) != Some(true))
    }
    fn supports_fast(&self) -> bool { self.offers("priority") }
    /// `provider/id` quando há provider: o catálogo do Pi repete ids entre providers (`valorModelo` do web).
    pub(in crate::app) fn value(&self) -> String { self.provider.as_ref().map(|p| format!("{p}/{}", self.id)).unwrap_or_else(|| self.id.clone()) }
    pub(in crate::app) fn label(&self) -> String { self.name.clone().unwrap_or_else(|| self.id.clone()) }
    fn hint(&self) -> String {
        let context = self.context.clone().or_else(|| self.context_length.map(|n| format!("{}K", (n / 1000.).round())));
        [self.name.as_ref().filter(|n| **n != self.id).map(|_| self.id.clone()), self.provider.clone(), self.provider_name.clone(), context,
            (self.vision.or(self.images) == Some(true)).then(|| "👁".to_owned())].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }
    fn origin(&self) -> controls::picker::Origin { controls::picker::Origin::of(&self.id, self.provider_name.as_deref().unwrap_or_default(), self.free) }
}

/// A chave de favorito de um modelo do OpenCode, a mesma do seletor da conversa.
fn opencode_key(model: &ModelOption) -> String { format!("opencode:{}", model.value()) }

/// Os blocos do menu do OpenCode: os favoritos (`None`), na ordem em que foram marcados, e um por provedor, onde o favorito
/// também continua. Na busca ficam só os provedores.
fn opencode_blocks<'a>(catalog: &'a [ModelOption], favorites: &[String], query: &str) -> Vec<(Option<String>, Vec<&'a ModelOption>)> {
    let found: Vec<&ModelOption> = catalog.iter().filter(|m| m.id != "default" && wanted(query, &m.label(), &m.hint())).collect();
    let starred: Vec<&ModelOption> = if query.is_empty() {
        favorites.iter().filter_map(|key| found.iter().copied().find(|m| opencode_key(m) == *key)).collect()
    } else { Vec::new() };
    let mut blocks = Vec::new();
    if !starred.is_empty() { blocks.push((None, starred)); }
    blocks.extend(controls::picker::by_provider(found, |m| m.origin().name).into_iter().map(|(title, list)| (Some(title), list)));
    blocks
}

pub(super) struct Catalog { models: Vec<ModelOption>, reduced: bool }

/// Os modelos do `/api/model-options`, uma linha por valor escolhível.
pub(in crate::app) fn catalog_models(value: &Value) -> Result<Vec<ModelOption>, String> {
    let mut models: Vec<ModelOption> = serde_json::from_value(value.get("models").cloned().unwrap_or_default()).map_err(|_| tr("invalid_response"))?;
    // O picker do Claude dá o mesmo id (`opus`) às versões antigas: escolher "Opus 4.6" abriria o Opus atual.
    // Linha que não dá para escolher de verdade não aparece.
    let mut seen = std::collections::HashSet::new();
    models.retain(|m| seen.insert(m.value()));
    Ok(models)
}

fn matched_model<'a>(catalog: &'a [ModelOption], provider: &str, local_proxy: bool, model: &str) -> Option<&'a ModelOption> {
    catalog.iter().find(|m| m.value() == model).or_else(|| {
        let base = model.strip_suffix("[1m]")?;
        catalog.iter().find(|m| provider == "claude" && local_proxy && m.fast && m.value() == base)
    })
}

fn chosen_model(catalog: &[ModelOption], provider: &str, local_proxy: bool, current: &str, next: &str) -> String {
    if provider == "claude" && current.ends_with("[1m]")
        && fast_model_available(catalog, provider, local_proxy, current)
        && fast_model_available(catalog, provider, local_proxy, next) {
        controls::context_model(next, true)
    } else { next.to_owned() }
}

fn remembered_choice(catalog: &[ModelOption], provider: &str, local_proxy: bool, remembered: (String, String)) -> (String, String) {
    let (value, effort) = remembered;
    let model = matched_model(catalog, provider, local_proxy, &value);
    let value = if model.is_some() { value } else { String::new() };
    let levels = match fixed_levels(provider) {
        Some(levels) => levels.iter().map(|l| (*l).to_owned()).collect(),
        None => model.map(|m| m.efforts.clone()).unwrap_or_default(),
    };
    let effort = if levels.contains(&effort) { effort } else { String::new() };
    (value, effort)
}

fn selected_model_valid(catalog: &[ModelOption], provider: &str, local_proxy: bool, model: &str) -> bool {
    !model.is_empty() && matched_model(catalog, provider, local_proxy, model).is_some()
}

fn fast_model_available(catalog: &[ModelOption], provider: &str, local_proxy: bool, model: &str) -> bool {
    matched_model(catalog, provider, local_proxy, model).is_some_and(|m| match provider {
        "codex" => m.supports_fast(),
        "claude" => local_proxy && m.fast,
        _ => false,
    })
}

fn ultrafast_model_available(catalog: &[ModelOption], provider: &str, local_proxy: bool, model: &str) -> bool {
    matched_model(catalog, provider, local_proxy, model).is_some_and(|m| match provider {
        "codex" => m.offers("ultrafast"),
        "claude" => local_proxy && m.fast && m.ultrafast,
        _ => false,
    })
}

fn reloaded_choice(catalog: &[ModelOption], provider: &str, local_proxy: bool,
    current: (String, String), remembered: (String, String)) -> (String, String) {
    let context = (provider == "claude" && local_proxy && !current.0.is_empty()).then_some(current.0.ends_with("[1m]"));
    let choice = if provider == "claude" && fast_model_available(catalog, provider, local_proxy, &current.0) { current } else { remembered };
    let (model, effort) = remembered_choice(catalog, provider, local_proxy, choice);
    let model = match context {
        Some(on) if fast_model_available(catalog, provider, local_proxy, &model) => controls::context_model(&model, on),
        _ => model,
    };
    (model, effort)
}

fn explicit_transfer_model(catalog:&[ModelOption],current:&str,preferred:Option<&str>) -> String {
    let selectable=|model:&&ModelOption| model.id != "default" && !model.value().is_empty();
    catalog.iter().filter(selectable).find(|model|model.value() == current)
        .or_else(||preferred.and_then(|preferred|catalog.iter().filter(selectable).find(|model|model.value() == preferred)))
        .or_else(||catalog.iter().find(selectable)).map(ModelOption::value).unwrap_or_default()
}

fn creation_tier(tier: Option<&str>, available: bool, ultrafast: bool, fresh: bool) -> Option<&str> {
    tier.filter(|tier| available && fresh && (matches!(*tier, "default" | "priority") || (*tier == "ultrafast" && ultrafast)))
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Motor {
    label: Option<String>,
    #[serde(default)] model: String,
    cliproxy_accounts: Option<Vec<crate::api::dto::CliProxyAccount>>,
    cliproxy_error: Option<String>,
    /// Contas que ficaram de fora; as outras servem.
    cliproxy_warning: Option<String>,
    cliproxy_binding: Option<String>,
    cliproxy_bound_account: Option<crate::api::dto::CliProxyAccount>,
    cliproxy_binding_error: Option<String>,
}

fn eligible_engine_account(account: &crate::api::dto::CliProxyAccount) -> bool {
    !account.account.is_empty() && ["codex:", "cliproxy:"].iter()
        .any(|kind| account.credential_id.strip_prefix(kind).is_some_and(|id| !id.is_empty()))
}

fn choose_engine_account<'a>(accounts: &'a [crate::api::dto::CliProxyAccount], selected: &str) -> Option<&'a str> {
    accounts.iter().find(|a| a.account == selected && eligible_engine_account(a))
        .or_else(|| accounts.iter().find(|a| eligible_engine_account(a))).map(|a| a.account.as_str())
}

fn engine_account_ready(motor: &Motor, account: &str) -> bool {
    motor.cliproxy_error.is_none() && if motor.cliproxy_binding.is_some() {
        motor.cliproxy_bound_account.as_ref().is_some_and(|a| a.account == account && eligible_engine_account(a))
    } else {
        motor.cliproxy_accounts.as_ref().is_none_or(|list| list.iter().any(|a| a.account == account && eligible_engine_account(a)))
    }
}

/// O Jev só existe com a chave guardada no servidor; o padrão é o `jev_padrao` lido de lá.
pub(super) struct Jev { key: bool, default: bool }

#[derive(Clone, Debug, Deserialize)]
pub(in crate::app) struct QuotaLine {
    id: String,
    #[serde(rename = "estado", default)] state: String,
    #[serde(rename = "janelas", default)] windows: Vec<QuotaWindow>,
    #[serde(rename = "motivo")] reason: Option<String>,
    /// Desligada da troca automática: nunca é destino de troca.
    #[serde(default)] limit_switch_off: bool,
    /// O plano da credencial Claude (`pro`, `max`).
    #[serde(rename = "plano", default)] plan: Option<String>,
    /// Lugar na ordem das contas escolhida pelo dono (1 = primeira).
    #[serde(default)] pin: Option<u32>,
}

#[derive(Clone, Debug, Deserialize)]
struct QuotaWindow { #[serde(rename = "rotulo")] label: String, pct: Option<f64>, reset_ts: Option<f64>,
    #[serde(rename = "por_modelo", default)] by_model: bool }

impl QuotaLine {
    fn windows(&self) -> impl Iterator<Item = (&QuotaWindow, f64)> { self.windows.iter().filter_map(|w| w.pct.filter(|p| p.is_finite()).map(|p| (w, p))) }
    fn priority_windows(&self) -> Vec<hangar_quota_priority::Window<'_>> {
        self.windows().map(|(w, pct)| hangar_quota_priority::Window { label: &w.label, pct, reset_ts: w.reset_ts, by_model: w.by_model }).collect()
    }
    /// O uso da conta: a janela geral mais cheia, com a que já virou valendo zero (o `accountUsedPct` do core).
    pub(in crate::app) fn used(&self, now: f64) -> Option<f64> { hangar_quota_priority::usage(&self.priority_windows(), now) }
    /// A janela da semana: o uso e a volta dela, quando a leitura os traz.
    pub(in crate::app) fn week(&self, now: f64) -> Option<(f64, Option<f64>)> {
        if self.state != "lida" { return None; }
        self.windows().find(|(w, _)| w.label == "7d").map(|(w, pct)| if w.reset_ts.is_some_and(|r| r <= now) { (0., None) } else { (pct, w.reset_ts) })
    }
    /// "5h 42% · 7d 18%, renova em 5 dias", vazio sem leitura (`resumoCota`). Os dias saem só na semana, com `now`.
    fn summary(&self, now: Option<f64>) -> String {
        if self.state != "lida" { return String::new(); }
        self.windows().map(|(w, p)| {
            let usage = format!("{} {}%", w.label, p.round());
            let Some(now) = now.filter(|now| w.label == "7d" && w.reset_ts.is_some_and(|r| r.is_finite() && r > *now)) else { return usage };
            let days = super::super::accounts::reset_days_text(w.reset_ts, now);
            format!("{usage}, {}", tr_shared("ctx_renova_em", &[("tempo", &days)]))
        }).collect::<Vec<_>>().join(" · ")
    }
}

/// Cota lida com a janela geral (sessão `5h` ou semana `7d`) cheia e ainda não renovada: `Some` com a volta, a da última
/// janela cheia (com duas, só volta quando as duas voltarem). Janela por modelo, leitura que não é `lida` ou janela cuja
/// volta já passou não bloqueiam: a leitura é de antes da renovação.
pub(in crate::app) fn exhausted(quota: &QuotaLine, now: f64) -> Option<Option<f64>> {
    if quota.state != "lida" { return None; }
    let full: Vec<&QuotaWindow> = quota.windows()
        .filter(|(w, pct)| matches!(w.label.as_str(), "5h" | "7d") && *pct >= 100. && w.reset_ts.is_none_or(|r| r > now))
        .map(|(w, _)| w).collect();
    if full.is_empty() { return None; }
    Some(full.iter().filter_map(|w| w.reset_ts).reduce(f64::max))
}

/// A cota da conta `id` (`claude:<dir>`, a credencial do Codex) na leitura de `/api/cotas`.
pub(in crate::app) fn quota_of<'a>(lines: &'a [QuotaLine], id: &str) -> Option<&'a QuotaLine> { lines.iter().find(|q| q.id == id) }

/// Uso a partir do qual a conta cede a vez, o mesmo do servidor e do `COTA_LIMITE` do core.
const QUOTA_LIMIT: f64 = hangar_quota_priority::QUOTA_LIMIT;

/// O uso pelas janelas gerais e a ordem do servidor (`hangar_quota_priority`) sobre as janelas desta tela.
fn quota_rank(quota: &QuotaLine, now: f64) -> Option<(f64, hangar_quota_priority::Priority)> {
    let windows = quota.priority_windows();
    let priority = hangar_quota_priority::priority(&windows, now)?.for_plan(quota.plan.as_deref()).pinned_at(quota.pin);
    Some((hangar_quota_priority::usage(&windows, now)?, priority))
}

/// A regra do servidor ao abrir (`quota_verdict`), para a tela mostrar a conta em que a sessão vai nascer: a escolhida
/// (`selected`) a 95% ou mais sai, entre as lidas de menos uso que ela (a maior janela, de qualquer tipo), para a de maior
/// `quota_priority`; empate fica com a ativa. `None` = fica (abaixo do limite, sem cota conhecida ou nenhuma melhor).
fn quota_switch(selected: Option<&str>, accounts: &[(&str, bool, Option<&QuotaLine>)], now: f64) -> Option<String> {
    // Como no servidor: a última leitura guardada de conta `expirada` conta; janela que já virou recomeçou do zero.
    let usage = |quota: Option<&QuotaLine>| quota?.windows().map(|(w, p)| if w.reset_ts.is_some_and(|r| r <= now) { 0. } else { p })
        .reduce(f64::max);
    let current = usage(accounts.iter().find(|a| Some(a.0) == selected)?.2)?;
    if current < QUOTA_LIMIT { return None; }
    // Destino só com leitura atual, como no servidor: a guardada de conta expirada vale só para a escolhida.
    accounts.iter().filter(|a| Some(a.0) != selected)
        .filter_map(|&(path, active, quota)| {
            let quota = quota.filter(|q| q.state == "lida" && !q.limit_switch_off)?;
            let (used, priority) = quota_rank(quota, now)?;
            Some((used, priority, active, path))
        })
        .filter(|a| a.0 < current)
        .reduce(|best, next| if (next.1, next.2) > (best.1, best.2) { next } else { best })
        .map(|(_, _, _, path)| path.to_owned())
}

/// "2h10", "35m", "3d4h": quanto falta para a janela voltar (`faltaPara` do web).
fn until(reset: Option<f64>, now: f64) -> String {
    let Some(s) = reset.filter(|r| r.is_finite()).map(|r| r - now).filter(|s| *s > 0.) else { return String::new() };
    let min = (s / 60.).floor() as i64;
    if min < 60 { return format!("{min}m"); }
    let h = min / 60;
    if h < 24 { return if min % 60 != 0 { format!("{h}h{:02}", min % 60) } else { format!("{h}h") }; }
    if h % 24 != 0 { format!("{}d{}h", h / 24, h % 24) } else { format!("{}d", h / 24) }
}

/// Conta Claude no seletor do diálogo: a esgotada aparece apagada e não se escolhe.
#[derive(Clone)]
pub(in crate::app) struct AccountChoice { choice: ModelChoice, exhausted: bool }

impl SearchableListItem for AccountChoice {
    type Value = String;
    fn title(&self) -> SharedString { self.choice.title() }
    fn value(&self) -> &String { self.choice.value() }
    fn render(&self, window: &mut Window, cx: &mut App) -> impl IntoElement { self.choice.render(window, cx) }
    fn disabled(&self) -> bool { self.exhausted }
}

/// Uma resposta de conta: criar (o POST e a lista relida) ou apagar (nome, caminho, o DELETE e a lista relida).
pub(in crate::app) enum AccountDone {
    Added(Result<Value, Failure>, Option<Result<Value, Failure>>),
    Deleted(String, String, Result<crate::api::Removed, Failure>, Option<Result<Value, Failure>>),
}

fn configs_of(result: Result<Value, Failure>) -> Result<Vec<ConfigDir>, String> {
    result.map_err(|e| Hangar::fetch_failure(&e)).and_then(|v| serde_json::from_value(v).map_err(|_| tr("invalid_response")))
}

async fn owner_config(api: &Api) -> (bool, Result<Option<Value>, Failure>) {
    match api.server_read(&["me"], &[], 8).await {
        Ok(me) if me.get("role").and_then(Value::as_str) == Some("guest") => return (false, Ok(None)),
        Ok(me) if me.get("role").and_then(Value::as_str) == Some("owner") => {},
        Err(error) if error.status == Some(404) => {},
        Err(error) => return (false, Err(error)),
        _ => return (false, Err(Failure::local(tr("invalid_response")))),
    }
    (true, api.server_read(&["config"], &[], 8).await.map(Some))
}

impl NewSession {
    pub(super) fn load_extras(&mut self, cx: &mut Context<Self>) {
        let (engines, config, quotas) = (self.engines.start(), self.jev.start(), self.quotas.start());
        self.request(cx, move |api, send| Box::pin(async move {
            let (e, c, q) = tokio::join!(api.server_read(&["engines"], &[], 15), owner_config(&api),
                api.server_read(&["cotas"], &[], 15));
            send(CreateReply::Engines(engines, e)).await;
            send(CreateReply::Config(config, c)).await;
            send(CreateReply::Quotas(quotas, q)).await;
        }));
    }

    /// A tela compacta também lê o modo padrão do servidor.
    pub(in crate::app) fn load_quotas(&mut self, cx: &mut Context<Self>) {
        let (seq, config) = (self.quotas.start(), self.jev.start());
        self.request(cx, move |api, send| Box::pin(async move {
            let (q, c) = tokio::join!(api.server_read(&["cotas"], &[], 15), owner_config(&api));
            send(CreateReply::Quotas(seq, q)).await;
            send(CreateReply::Config(config, c)).await;
        }));
    }

    /// As contas Claude oferecidas. O `/api/cotas` só traz conta de verdade (carimbada pelo app) e a ativa, o mesmo corte do
    /// `/api/credenciais` da página Contas: pasta de backup (`~/.claude-x.bak-…`) fica fora. Sem a cota lida, vão todas.
    pub(super) fn accounts(&self) -> impl Iterator<Item = &ConfigDir> {
        let quotas = self.quotas.ok();
        self.configs.ok().into_iter().flatten()
            .filter(move |c| c.active || quotas.is_none_or(|list| list.iter().any(|q| q.id.strip_prefix("claude:") == Some(c.path.as_str()))))
    }

    fn selected_engine(&self) -> Option<&Motor> {
        (self.provider == "claude").then(|| self.engines.ok()?.iter().find(|(name, _)| *name == self.engine).map(|(_, motor)| motor)).flatten()
    }

    pub(super) fn proxy_accounts(&self) -> Option<&[crate::api::dto::CliProxyAccount]> {
        self.selected_engine()?.cliproxy_accounts.as_deref()
    }

    pub(super) fn proxy_binding(&self) -> Option<&str> {
        self.selected_engine()?.cliproxy_binding.as_deref()
    }

    pub(super) fn proxy_account(&self) -> Option<&crate::api::dto::CliProxyAccount> {
        self.proxy_accounts()?.iter().find(|a| a.account == self.engine_account)
    }

    pub(super) fn engine_ready(&self) -> bool {
        if self.provider != "claude" || self.engine.is_empty() { return true; }
        !self.engines.loading && self.selected_engine().is_some_and(|m| engine_account_ready(m, &self.engine_account))
            && (self.proxy_accounts().is_none() || (!self.models.loading && self.models.ok().is_some_and(|c| !c.models.is_empty())
                && self.config.as_ref().is_some_and(|path| self.configs.ok().is_some_and(|list| list.iter().any(|c| &c.path == path)))))
    }

    pub(super) fn resume_ready(&self) -> bool {
        self.engine_ready() && (self.proxy_accounts().is_none() || selected_model_valid(self.catalog(), self.provider, true, &self.model))
    }

    pub(super) fn proxy_note(&self) -> Option<String> {
        if self.provider != "claude" || self.engine.is_empty() { return None; }
        if self.engines.loading { return Some(tr("loading")); }
        if let Some(Err(error)) = &self.engines.value { return Some(error.clone()); }
        let Some(motor) = self.selected_engine() else { return Some(tr("create_engine_missing").replace("{name}", &self.engine)); };
        if let Some(error) = motor.cliproxy_binding_error.as_ref().or(motor.cliproxy_error.as_ref()) { return Some(tr("create_proxy_error").replace("{reason}", error)); }
        let accounts = motor.cliproxy_accounts.as_ref()?;
        if accounts.is_empty() { return Some(tr("create_proxy_no_accounts")); }
        if self.proxy_account().is_none() { return Some(tr("create_proxy_choose_account")); }
        if self.configs.loading { return Some(tr("loading")); }
        if let Some(Err(error)) = &self.configs.value { return Some(error.clone()); }
        if self.config.is_none() { return Some(tr("new_chat_no_accounts")); }
        if !self.models.loading && self.models.ok().is_some_and(|c| c.models.is_empty()) { return Some(tr("create_proxy_no_models")); }
        None
    }

    pub(super) fn build_engine_account_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(accounts) = self.proxy_accounts() else {
            self.engine_account.clear();
            self.engine_account_pick = None;
            return;
        };
        let bound = self.selected_engine().filter(|m| m.cliproxy_binding.is_some())
            .map(|m| m.cliproxy_bound_account.as_ref().map(|a| a.account.clone()).unwrap_or_default());
        if let Some(account) = bound {
            self.engine_account = account;
            self.engine_account_pick = None;
            return;
        }
        let selected = choose_engine_account(accounts, &self.engine_account).unwrap_or_default().to_owned();
        self.engine_account = selected;
        let choices: Vec<ModelChoice> = self.proxy_accounts().unwrap_or_default().iter().filter(|a| eligible_engine_account(a)).map(|a| ModelChoice {
            id: a.account.clone(), label: if a.label.is_empty() { a.email.clone() } else { a.label.clone() },
            hint: [Some(a.email.clone()), self.quota_of(&a.credential_id).map(|q| q.summary(None))]
                .into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "),
        }).collect();
        let at = choices.iter().position(|a| a.id == self.engine_account);
        self.engine_account_pick = Some(picker(choices, at, false, |this, account, window, cx| {
            if this.creating || this.engine_account == account { return; }
            this.scheduled_touch(&["engine_account", "model", "effort", "service_tier", "subagent_model"]);
            this.engine_account = account;
            this.load_models(window, cx);
        }, window, cx));
    }

    /// O catálogo da conta escolhida reconfirma a escolha do proxy antes de deixá-la criar.
    pub(super) fn load_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_customizations(window, cx);
        let seq = self.models.start();
        self.defaults_ready = false;
        self.account_mode = Default::default();
        if self.proxy_accounts().is_none() { self.model.clear(); self.effort.clear(); }
        self.subagent.clear();
        self.service_tier = None;
        self.build_model_picks(window, cx);
        if (self.provider == "codex" && self.codex_account.is_empty())
            || (self.provider == "claude" && !self.engine.is_empty()
                && !self.selected_engine().is_some_and(|m| engine_account_ready(m, &self.engine_account))) {
            self.models.finish(seq, Ok(Catalog { models: Vec::new(), reduced: false }));
            return;
        }
        let mut query = vec![("provider".to_owned(), self.provider.to_owned())];
        if self.provider == "claude" && !self.engine.is_empty() {
            query.push(("engine".into(), self.engine.clone()));
            if self.proxy_accounts().is_some() { query.push(("engine_account".into(), self.engine_account.clone())); }
        }
        if let Some(config) = self.config.clone() { query.push(("config_dir".into(), config)); }
        if self.provider == "codex" { query.push(("codex_account".into(), self.codex_account.clone())); }
        // O catálogo do Antigravity é o que o agy lista para a conta escolhida.
        if self.provider == "antigravity" { query.push(("conta".into(), self.agy_route().to_owned())); }
        // A primeira leitura do OpenCode sobe o serviço dele antes de listar.
        let seconds = if self.provider == "opencode" { 60 } else { 30 };
        let default_key = self.default_key();
        let scope = self.default_scope();
        self.request(cx, move |api, send| Box::pin(async move {
            let legacy = tokio::task::spawn_blocking(move || crate::appearance::harness_default(&default_key)).await.unwrap_or_default();
            let scope: Vec<_> = scope.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let (saved, account_mode) = match api.read_session_default_and_mode(&scope, legacy).await {
                Ok((saved, mode)) => (Ok(saved), mode),
                Err(error) => (Err(error), Default::default()),
            };
            send(CreateReply::AccountMode(seq, account_mode)).await;
            // Sem padrão marcado no servidor, o modelo fica no padrão dele: nada lembrado neste computador entra.
            let remembered = saved.as_ref().ok().and_then(|saved| saved.as_ref())
                .map(|(m, e, _)| (m.clone(), e.clone())).unwrap_or_default();
            let query: Vec<(&str, &str)> = query.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            send(CreateReply::Models(seq, api.server_read(&["model-options"], &query, seconds).await, remembered, saved)).await
        }));
    }

    /// A conta do proxy também separa o padrão: seu catálogo pode ser diferente.
    fn default_key(&self) -> String {
        let key = format!("{}:{}:{}", self.link.api.identity(), self.provider, if self.provider == "claude" { self.engine.as_str() } else { "" });
        if self.proxy_accounts().is_some() { format!("{key}:account:{}", self.engine_account) } else { key }
    }

    fn default_scope(&self) -> Vec<(&'static str, String)> {
        let mut query = vec![("provider", self.provider.to_owned())];
        if self.provider == "claude" && !self.engine.is_empty() {
            query.push(("engine", self.engine.clone()));
            if self.proxy_accounts().is_some() { query.push(("engine_account", self.engine_account.clone())); }
        }
        query
    }

    fn current_choice(&self) -> (String, String, String) {
        let permission = if self.is_transfer() { self.saved_default.as_ref().map(|s| s.2.clone()).unwrap_or_default() }
            else if self.permissions().is_some() { self.permission.clone() } else { String::new() };
        (self.model.clone(), self.effort.clone(), permission)
    }

    /// Marcar grava modelo, esforço e permissão de agora como padrão do harness; desmarcar apaga. Marcado = a escolha de agora é o padrão.
    pub(super) fn render_default_check(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.models.ok()?;
        if self.proxy_accounts().is_some() && !self.engine_ready() { return None; }
        let checked = self.saved_default.as_ref() == Some(&self.current_choice());
        let label = tr("create_default_for_harness").replace("{harness}", provider_name(self.provider));
        let spread = self.render_spread(SpreadOf::Default, cx);
        Some(div().px(px(4.)).flex().flex_col().gap(px(6.)).child(Checkbox::new("create-default-harness").label(label).checked(checked).disabled(self.creating || self.default_saving || !self.defaults_ready)
            .on_change(cx.listener(|this, on: &bool, _, cx| {
                if this.default_saving { return; }
                let value = on.then(|| this.current_choice());
                this.default_saving = true;
                this.default_save_seq += 1;
                let (save_seq, scope_seq, scope) = (this.default_save_seq, this.models.seq, this.default_scope());
                let mirror = this.provider == "claude" && this.engine.is_empty() && this.proxy_accounts().is_none();
                if this.spreads[SpreadOf::Default as usize].on {
                    this.spreads[SpreadOf::Default as usize].write = Some(this.default_write(value.clone()));
                    this.spread(SpreadOf::Default, None, cx);
                }
                this.request(cx, move |api, send| Box::pin(async move {
                    let scope: Vec<_> = scope.iter().map(|(k, v)| (*k, v.as_str())).collect();
                    let result = api.save_session_default(&scope, value.clone(), false).await;
                    let saved = result.is_ok();
                    send(CreateReply::HarnessDefaultSaved(save_seq, scope_seq, result)).await;
                    if let Some((model, effort, permission)) = value.filter(|_| saved && mirror) {
                        send(CreateReply::ClaudeDefaultSaved(api.server_send(reqwest::Method::POST, &["claude", "defaults"],
                            Some(serde_json::json!({"model": model, "effort": effort, "permission": permission})), 10).await)).await;
                    }
                }));
                cx.notify();
            }))).children(spread))
    }

    /// O padrão de agora como gravação a repetir; com motor, ele precisa existir na outra máquina.
    fn default_write(&self, value: Option<(String, String, String)>) -> SpreadWrite {
        SpreadWrite::Default {
            scope: self.default_scope(), value,
            mirror: self.provider == "claude" && self.engine.is_empty() && self.proxy_accounts().is_none(),
            engine: (self.provider == "claude" && !self.engine.is_empty()).then(|| self.engine.clone()),
        }
    }

    /// As outras máquinas próprias: a desta tela já recebe a gravação pelo caminho de sempre.
    fn other_servers(&self) -> Vec<ServerChoice> {
        self.link.servers.iter().filter(|s| !self.current_server(s)).cloned().collect()
    }

    /// Repete a última gravação em cada outra máquina (ou só em `only`, no tentar de novo), em paralelo; cada uma responde
    /// por si.
    fn spread(&mut self, of: SpreadOf, only: Option<String>, cx: &mut Context<Self>) {
        let targets: Vec<ServerChoice> = self.other_servers().into_iter().filter(|s| only.as_ref().is_none_or(|key| *key == s.key)).collect();
        let spread = &mut self.spreads[of as usize];
        let Some(write) = spread.write.clone() else { return };
        if only.is_none() {
            spread.seq += 1;
            spread.results = targets.iter()
                .map(|s| (s.key.clone(), crate::app::tags::machine_name(None, &s.label, &s.address), Applied::Pending)).collect();
        }
        for result in spread.results.iter_mut().filter(|r| targets.iter().any(|s| s.key == r.0)) { result.2 = Applied::Pending; }
        let seq = spread.seq;
        for server in targets {
            let write = write.clone();
            self.request(cx, move |_, send| Box::pin(async move {
                let result = match Api::new(&server.address, &server.token) { Ok(api) => spread_one(api, write).await, Err(error) => Err(error) };
                send(CreateReply::Spread(of, seq, server.key, applied(result))).await
            }));
        }
        cx.notify();
    }

    /// Marcar repete na hora o que já está valendo aqui (o padrão marcado, o 1M lido); desmarcar só esconde os resultados.
    fn set_spread(&mut self, of: SpreadOf, on: bool, cx: &mut Context<Self>) {
        let write = match of {
            SpreadOf::Default => self.saved_default.clone().filter(|saved| *saved == self.current_choice()).map(|v| self.default_write(Some(v))),
            SpreadOf::Context => self.context_on.map(SpreadWrite::Context),
        };
        let spread = &mut self.spreads[of as usize];
        spread.on = on;
        if !on { (spread.write, spread.results) = (None, Vec::new()); spread.seq += 1; cx.notify(); return; }
        spread.write = write;
        self.spread(of, None, cx);
        cx.notify();
    }

    /// A caixa "Em todas as minhas máquinas" e uma linha por outra máquina, com tentar de novo para quem não respondeu ou recusou.
    fn render_spread(&self, of: SpreadOf, cx: &mut Context<Self>) -> Option<Div> {
        if self.other_servers().is_empty() || self.is_transfer() { return None; }
        let spread = &self.spreads[of as usize];
        let id = match of { SpreadOf::Default => "create-spread-default", SpreadOf::Context => "create-spread-context" };
        let lines = spread.results.iter().map(|(key, name, status)| {
            let (text, color, retry) = match status {
                Applied::Pending => (tr("loading"), theme::muted(), false),
                Applied::Ok => (tr_shared("tags_apply_ok", &[]), theme::success(), false),
                Applied::Offline => (tr_shared("tags_apply_offline", &[]), theme::warning(), true),
                Applied::Old => (tr_shared("tags_apply_old", &[]), theme::muted(), false),
                Applied::Absent => (tr_shared("tags_apply_absent", &[]), theme::muted(), false),
                Applied::Failed(reason) => (tr_shared("tags_apply_failed", &[("reason", reason)]), theme::danger(), true),
            };
            let key = key.clone();
            div().flex().items_center().gap(px(8.)).pl(px(24.)).text_size(px(12.))
                .child(div().min_w_0().truncate().text_color(theme::muted()).child(name.clone()))
                .child(div().id(SharedString::from(format!("{id}-{key}"))).role(Role::Status).min_w_0().text_color(color).whitespace_normal().child(text))
                .when(retry, |el| el.child(Button::new(SharedString::from(format!("{id}-retry-{key}"))).ghost().xsmall()
                    .label(tr_shared("tags_apply_retry", &[])).disabled(self.creating)
                    .on_click(cx.listener(move |this, _, _, cx| this.spread(of, Some(key.clone()), cx)))))
        }).collect::<Vec<_>>();
        // Marcada sem padrão salvo igual à escolha, não há o que enviar; calada, parecia aplicada.
        let waiting = matches!(of, SpreadOf::Default) && spread.on && spread.write.is_none() && spread.results.is_empty();
        Some(div().flex().flex_col().gap(px(4.))
            .child(Checkbox::new(id).label(tr_shared("tags_apply_all", &[])).checked(spread.on).disabled(self.creating)
                .on_change(cx.listener(move |this, on: &bool, _, cx| this.set_spread(of, *on, cx))))
            .children(lines)
            .when(waiting, |el| el.child(div().id(SharedString::from(format!("{id}-waiting"))).role(Role::Status).pl(px(24.))
                .text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(tr_shared("tags_apply_needs_default", &[])))))
    }

    pub(super) fn receive_models(&mut self, seq: u64, result: Result<Value, Failure>, remembered: (String, String),
        saved: Result<Option<(String, String, String)>, Failure>, window: &mut Window, cx: &mut Context<Self>) {
        if seq != self.models.seq { return; }
        self.defaults_ready = saved.is_ok();
        if let Err(error) = &saved { self.error = Some(tr("create_default_failed").replace("{erro}", &Hangar::fetch_failure(error))); }
        let result = saved.as_ref().map_err(Clone::clone).and(result);
        let saved = saved.ok().flatten();
        let preferred_model=result.as_ref().ok().and_then(|value|value["default"].as_str()).map(str::to_owned);
        let catalog = result.map_err(|e| Hangar::fetch_failure(&e)).and_then(|v| {
            Ok(Catalog { models: catalog_models(&v)?, reduced: v.get("reduced").and_then(Value::as_bool).unwrap_or(false) })
        });
        if !self.models.finish(seq, catalog) { return; }
        // Permissão escolhida à mão nesta tela fica; "" é a opção "Padrão" do seletor.
        if let Some(permission) = saved.as_ref().map(|s| s.2.clone()).filter(|p| !self.permission_touched
            && self.permissions().is_some_and(|list| p.is_empty() || list.contains(&p.as_str()))) {
            self.permission = permission;
            self.build_permission_pick(window, cx);
        }
        self.saved_default = saved;
        // O lembrado só volta com a lista lida, se ainda estiver nela, e o esforço só se couber no modelo que ficou.
        if self.models.ok().is_some() {
            (self.model, self.effort) = reloaded_choice(self.catalog(), self.provider, self.proxy_accounts().is_some(),
                (self.model.clone(), self.effort.clone()), remembered);
        }
        if self.is_transfer() && self.provider == "claude" && self.models.ok().is_some() {
            let preferred=self.saved_default.as_ref().map(|saved|saved.0.as_str())
                .filter(|model|self.catalog().iter().any(|row|row.value() == *model)).or(preferred_model.as_deref());
            self.model=explicit_transfer_model(self.catalog(),&self.model,preferred);
            if !self.levels().contains(&self.effort) {self.effort.clear();}
        }
        if self.scheduled && self.models.ok().is_some() && !self.configs.loading && !self.codex.loading && (self.provider != "claude" || self.engine.is_empty() || !self.engines.loading) {
            if let Some(template) = self.scheduled_template.take().filter(|_| !self.model_choice_touched) {
                if let Some(model) = template["model"].as_str().filter(|wanted| self.catalog().iter().any(|model| model.value() == *wanted)) { self.model = model.to_owned(); }
                if let Some(effort) = template["effort"].as_str() { self.effort = effort.to_owned(); }
                if let Some(subagent) = template["subagent_model"].as_str() { self.subagent = subagent.to_owned(); }
                if let Some(permission) = template["permission_mode"].as_str() { self.permission = permission.to_owned(); self.permission_touched = true; }
                self.service_tier = template["service_tier"].as_str().map(str::to_owned);
            }
        }
        self.build_model_picks(window, cx);
        self.settle_wish(window, cx);
    }

    fn catalog(&self) -> &[ModelOption] { self.models.ok().map(|c| c.models.as_slice()).unwrap_or_default() }

    /// O modelo e o esforço de um atalho, pelo mesmo caminho do menu; `false` quando algum não existe no catálogo lido e
    /// ficou no padrão.
    pub(super) fn apply_wished_model(&mut self, model: Option<&str>, effort: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut whole = true;
        let proxy = self.proxy_accounts().is_some();
        if let Some(wanted) = model {
            if matched_model(self.catalog(), self.provider, proxy, wanted).is_some() {
                self.model_choice_touched = true;
                self.model = chosen_model(self.catalog(), self.provider, proxy, &self.model, wanted);
                if !self.fast_available() { self.service_tier = None; }
            } else { whole = false; }
        }
        if !self.levels().contains(&self.effort) { self.effort.clear(); }
        if let Some(wanted) = effort {
            if self.levels().iter().any(|level| level == wanted) {
                self.model_choice_touched = true;
                self.effort = wanted.to_owned();
            } else { whole = false; }
        }
        self.build_model_picks(window, cx);
        whole
    }

    /// O modelo de subagente e a velocidade guardados, no catálogo da conta nova; `false` quando algum não existe nela.
    pub(super) fn restore_extras(&mut self, subagent: Option<&str>, tier: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut whole = true;
        if let Some(wanted) = subagent {
            if self.catalog().iter().any(|m| m.value() == wanted) {
                self.subagent = wanted.to_owned();
                self.build_model_picks(window, cx);
            } else { whole = false; }
        }
        if let Some(wanted) = tier {
            if self.fast_available() && (wanted != controls::SPEED_TIERS[2] || self.ultrafast_available()) {
                self.service_tier = Some(wanted.to_owned());
            } else { whole = false; }
        }
        whole
    }

    pub(super) fn has_transfer_models(&self) -> bool { self.models.ok().is_some_and(|c| !c.models.is_empty()) }

    pub(super) fn transfer_quota_pct(&self) -> Option<f64> {
        let credential = if self.provider == "claude" { format!("claude:{}", self.config.as_deref()?) }
            else { self.codex.ok()?.iter().find(|a| a.id == self.codex_account)?.credential_id.clone()? };
        let quota = self.quota_of(&credential)?;
        if quota.state != "lida" { return None; }
        let now = chrono::Local::now().timestamp() as f64;
        quota.windows().filter(|(w, _)| matches!(w.label.as_str(), "5h" | "7d") && w.reset_ts.is_none_or(|r| r > now))
            .map(|(_, pct)| pct).reduce(f64::max)
    }

    /// Os níveis do modelo escolhido: fechados por provider, e os do próprio modelo no Codex e no OpenCode.
    pub(super) fn levels(&self) -> Vec<String> {
        match fixed_levels(self.provider) {
            Some(levels) => levels.iter().map(|l| (*l).to_owned()).collect(),
            None => self.catalog().iter().find(|m| m.id == self.model).map(|m| m.efforts.clone()).unwrap_or_default(),
        }
    }

    pub(super) fn fast_available(&self) -> bool {
        fast_model_available(self.catalog(), self.provider, self.proxy_accounts().is_some(), &self.model)
    }

    fn ultrafast_available(&self) -> bool {
        ultrafast_model_available(self.catalog(), self.provider, self.proxy_accounts().is_some(), &self.model)
    }

    pub(super) fn service_tier_for_creation(&self) -> Option<&str> {
        creation_tier(self.service_tier.as_deref(), self.fast_available(), self.ultrafast_available(),
            !self.is_transfer() && self.baton.is_none() && !self.want_resume)
    }

    pub(super) fn render_fast_choice(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !(self.provider == "codex" || (self.provider == "claude" && self.proxy_accounts().is_some()))
            || self.is_transfer() || self.baton.is_some() || self.want_resume { return None; }
        let (available, ultrafast) = (self.fast_available(), self.ultrafast_available());
        let selected = controls::SPEED_TIERS.iter().position(|t| Some(*t) == self.service_tier_for_creation()).unwrap_or(0);
        let (labels, hints) = controls::speed_texts();
        let hint = if !available { tr("ctl_fast_unavailable") }
            else if self.service_tier.is_none() { tr("create_fast_default_hint") }
            else if ultrafast { hints[selected].clone() }
            else { format!("{} {}", hints[selected], tr("ctl_speed_ultrafast_unavailable")) };
        let enabled = [available && !self.creating, available && !self.creating, ultrafast && !self.creating];
        let off_note = tr(if available { "ctl_speed_ultrafast_unavailable" } else { "ctl_fast_unavailable" });
        Some(div().flex().flex_col().gap_1().px_2().py_1()
            .child(div().text_sm().child(tr("ctl_speed")))
            .child(super::super::settings::segments_where("new-chat-speed", &labels, &hints, selected, &enabled,
                self.creating && available, off_note, |this: &mut Self, n, _, cx| {
                    if !this.fast_available() || (n == 2 && !this.ultrafast_available()) { return; }
                    this.scheduled_touch(&["service_tier"]);
                    this.service_tier = Some(controls::SPEED_TIERS[n].into());
                    cx.notify();
                }, cx))
            .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(hint)))
    }

    pub(super) fn render_engine_context(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.provider != "claude" || !self.fast_available() { return None; }
        Some(div().flex().items_center().gap_2().px_2().py_1()
            .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                .child(div().text_sm().child(tr("create_context_title")))
                .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr("create_engine_context_help"))))
            .child(Switch::new("new-chat-engine-context").small().checked(self.model.ends_with("[1m]"))
                .accessibility_label(tr("create_context_title")).disabled(self.creating || !self.engine_ready())
                .on_change(cx.listener(|this, on: &bool, window, cx| {
                    if this.creating || !this.engine_ready() || this.provider != "claude" || !this.fast_available() { return; }
                    this.scheduled_touch(&["model"]);
                    this.model = controls::context_model(&this.model, *on);
                    this.model_choice_touched = true;
                    this.build_model_picks(window, cx);
                    cx.notify();
                }))))
    }

    /// A permissão existe para o Claude, o Kimi, o Codex sem terminal, o Antigravity e o OpenCode, cada um com a própria lista.
    pub(super) fn permissions(&self) -> Option<&'static [&'static str]> {
        if self.is_transfer() { return None; }
        match (self.provider, self.headless_on() && !self.headless_inherited()) {
            ("claude", _) => Some(&PERMISSIONS),
            ("kimi", _) => Some(&["yolo", "auto"]),
            ("codex", true) => Some(&CODEX_PERMISSIONS),
            ("antigravity", true) => Some(&AGY_HEADLESS_PERMISSIONS),
            // Sem o `manual`, que o `agy` com terminal não tem.
            ("antigravity", false) => Some(&AGY_TERMINAL_PERMISSIONS),
            ("opencode", _) => Some(&OPENCODE_PERMISSIONS),
            _ => None,
        }
    }

    fn pick_at(choices: &[ModelChoice], value: &str) -> Option<usize> { choices.iter().position(|c| c.id == value).or(Some(0)) }

    /// Os seletores do trio e do subagente, montados de novo quando a lista ou o valor muda por fora do clique.
    pub(super) fn build_model_picks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let default = || ModelChoice { id: String::new(), label: tr("create_default"), hint: String::new() };
        let models: Vec<ModelChoice> = std::iter::once(default()).chain(self.catalog().iter().filter(|m| m.id != "default")
            .map(|m| ModelChoice { id: m.value(), label: m.label(), hint: m.hint() })).collect();
        let selected = matched_model(self.catalog(), self.provider, self.proxy_accounts().is_some(), &self.model)
            .map(ModelOption::value).unwrap_or_else(|| self.model.clone());
        let at = Self::pick_at(&models, &selected);
        self.model_pick = Some(picker(models, at, true, |this, id, window, cx| {
            this.scheduled_touch(&["model", "effort", "service_tier"]);
            this.model_choice_touched = true;
            this.wish = None; this.model = chosen_model(this.catalog(), this.provider, this.proxy_accounts().is_some(), &this.model, &id);
            if !this.fast_available() { this.service_tier = None; }
            // Trocar de modelo pode tirar o nível escolhido da lista (no Codex e no OpenCode eles são por modelo).
            if !this.levels().contains(&this.effort) { this.effort.clear(); }
            this.build_effort_pick(window, cx);
        }, window, cx));
        let subagents: Vec<ModelChoice> = std::iter::once(ModelChoice { id: String::new(), label: tr("create_subagent_default"), hint: String::new() })
            .chain(self.catalog().iter().filter(|m| m.id != "default").map(|m| ModelChoice { id: m.value(), label: m.label(), hint: String::new() })).collect();
        let at = Self::pick_at(&subagents, &self.subagent);
        self.subagent_pick = Some(picker(subagents, at, true, |this, id, _, _| { this.scheduled_touch(&["subagent_model"]); this.model_choice_touched = true; this.subagent = id; }, window, cx));
        self.build_effort_pick(window, cx);
        self.build_permission_pick(window, cx);
    }

    fn build_effort_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choices: Vec<ModelChoice> = std::iter::once(String::new()).chain(self.levels())
            .map(|n| ModelChoice { label: if n.is_empty() { tr("create_default") } else { n.clone() }, id: n, hint: String::new() }).collect();
        let at = Self::pick_at(&choices, &self.effort);
        self.effort_pick = Some(picker(choices, at, false, |this, id, _, _| { this.scheduled_touch(&["effort"]); this.model_choice_touched = true; this.wish = None; this.effort = id; }, window, cx));
    }

    /// O nome do modo no seletor. O "padrão" do Antigravity e do OpenCode diz o modo que o servidor vai usar.
    pub(super) fn permission_shown(&self, mode: &str) -> String {
        let account = if self.headless_on() && !self.headless_inherited() { &self.account_mode.headless } else { &self.account_mode.terminal };
        match account.as_deref().filter(|_| mode.is_empty() && matches!(self.provider, "antigravity" | "opencode")) {
            Some(account) => tr("create_permission_default_as").replace("{mode}", &permission_label(account, self.provider)),
            None => permission_label(mode, self.provider),
        }
    }

    /// O `manual` salvo do Antigravity, descartado porque a lista chegou antes do modo do servidor, volta quando passa a caber.
    /// Só nele: o catálogo dele sempre é lido de fato, então, terminada a leitura, o padrão guardado é o dele, e não o do agente
    /// de antes (o Codex sem conta termina a leitura sem ler nada).
    pub(super) fn restore_saved_permission(&mut self) {
        if self.provider != "antigravity" || self.permission_touched || self.models.loading { return; }
        let Some(saved) = self.saved_default.as_ref().map(|s| s.2.clone()) else { return };
        if self.permissions().is_some_and(|list| list.contains(&saved.as_str())) { self.permission = saved; }
    }

    pub(super) fn build_permission_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modes) = self.permissions() else { self.permission_pick = None; return };
        // O `manual` escolhido sem terminal não vai para o agy com terminal, que recusaria a abertura.
        if self.provider == "antigravity" && !self.permission.is_empty() && !modes.contains(&self.permission.as_str()) { self.permission.clear(); }
        let choices: Vec<ModelChoice> = std::iter::once(ModelChoice { id: String::new(), label: self.permission_shown(""), hint: String::new() })
            .chain(modes.iter().map(|m| ModelChoice { id: (*m).into(), label: if self.provider == "kimi" { permission_label(m, self.provider) } else { (*m).into() }, hint: String::new() })).collect();
        let at = Self::pick_at(&choices, &self.permission);
        self.permission_pick = Some(picker(choices, at, false, |this, id, _, _| { this.scheduled_touch(&["permission_mode"]); (this.permission, this.permission_touched) = (id, true); }, window, cx));
    }

    /// A dica da conta Claude: "atual · 5h 42% · 7d 18%, renova em 5 dias".
    pub(super) fn config_hint(&self, c: &ConfigDir) -> String {
        let now = chrono::Local::now().timestamp() as f64;
        let quota = self.quota_of(&format!("claude:{}", c.path)).map(|q| q.summary(Some(now))).unwrap_or_default();
        [c.active.then(|| tr("create_current")), Some(quota).filter(|q| !q.is_empty())].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }

    /// A pílula de modelo da tela sem sessão, dentro do compositor: o provider, o modelo e o esforço escolhidos.
    pub(super) fn render_model_pill(&self, cx: &mut Context<Self>) -> Div {
        let id = Menu::Model.anchor();
        let model = matched_model(self.catalog(), self.provider, self.proxy_accounts().is_some(), &self.model).map(ModelOption::label)
            .unwrap_or_else(|| provider_name(self.provider).to_owned());
        popup::anchor(div(), id).child(chrome::pill_button(id, cx).gap(px(6.)).selected(self.menu.get() == Some(Menu::Model)).disabled(self.creating)
            .accessibility_label(format!("{}: {model}", tr("create_model")))
            .child(chrome::provider_glyph(self.provider, 16.))
            .child(div().max_w(px(160.)).truncate().text_xs().font_weight(FontWeight::SEMIBOLD).child(model))
            .when(!self.effort.is_empty(), |el| el.child(div().text_xs().text_color(theme::muted()).child(self.effort.clone())))
            .when_some(controls::speed_label(self.service_tier_for_creation()), |el, speed|
                el.child(div().id("new-chat-fast-active").text_xs().text_color(theme::muted()).child(speed)))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_menu(Menu::Model, window, cx))))
    }

    pub(super) fn render_transfer_model(&self, cx: &mut Context<Self>) -> Div {
        use gpui_kit::component::popover::Popover;
        let title = matched_model(self.catalog(), self.provider, self.proxy_accounts().is_some(), &self.model).map(ModelOption::label).unwrap_or_else(|| tr("create_default"));
        let view = cx.entity().downgrade();
        let opening = view.clone();
        div().flex().flex_col().gap_2().child(label(tr("create_model")))
            .child(Popover::new("transfer-model-menu").open(self.menu.get() == Some(Menu::Model))
                .trigger(Button::new("transfer-model-trigger").outline().label(title).icon(IconName::ChevronDown)
                    .disabled(self.creating || self.models.loading || !self.has_transfer_models()).accessibility_label(tr("create_model")))
                .content(move |_, window, cx| view.update(cx, |view, cx| view.render_model_menu(cx)
                    .w(px(720.).min(window.viewport_size().width - window.rem_size() * 2.))
                    .into_any_element()).unwrap_or_else(|_| div().into_any_element()))
                .on_open_change(move |open, window, cx| { let _ = opening.update(cx, |view, cx| {
                    view.menu.set(open.then_some(Menu::Model));
                    if *open { view.menu_query.update(cx, |input, cx| { input.set_value("", window, cx); input.focus(window, cx); }); }
                    cx.notify();
                }); }))
            .when(!self.effort.is_empty(), |el| el.child(muted(format!("{}: {}", tr("create_effort"), self.effort))))
    }

    /// A busca vai abrir num menu ou trocar de agente: o campo diz o que acha, e os favoritos são os de agora.
    pub(super) fn prepare_menu_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let opencode = self.menu.get() == Some(Menu::Model) && self.provider == "opencode";
        if opencode {
            self.favorites = controls::picker::read_favorites();
            self.offers = controls::offers::State::opened(&self.model);
        }
        let hint = if opencode { controls::picker::search_label("opencode") } else { tr("ctl_search") };
        self.menu_query.update(cx, |input, cx| input.set_placeholder(hint, window, cx));
    }

    /// Linha de modelo do menu; `slot` separa a mesma linha mostrada nos favoritos e no provedor dela.
    fn model_row(&self, slot: &str, glyph: &str, id: String, name: AnyElement, end: Option<AnyElement>, cx: &mut Context<Self>) -> Button {
        // Só o `[1m]` casa com um id diferente do escolhido: procurar no catálogo em toda linha pesaria numa lista longa.
        let on = self.model == id || self.model.ends_with("[1m]")
            && matched_model(self.catalog(), self.provider, self.proxy_accounts().is_some(), &self.model).is_some_and(|m| m.value() == id);
        controls::picker::row_view(SharedString::from(format!("new-chat-model-{slot}{id}")), glyph, name, on, false, end, None)
            .disabled(self.creating || (self.proxy_accounts().is_some() && !self.engine_ready()))
            .on_click(cx.listener(move |this, _, window, cx| this.choose_model(&id, window, cx)))
    }

    /// O menu fica aberto: o raciocínio, ao lado, costuma ser a escolha seguinte.
    fn choose_model(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.model_choice_touched = true;
        self.wish = None;
        self.model = chosen_model(self.catalog(), self.provider, self.proxy_accounts().is_some(), &self.model, id);
        if !self.fast_available() { self.service_tier = None; }
        if !self.levels().contains(&self.effort) { self.effort.clear(); }
        self.build_effort_pick(window, cx);
        cx.notify();
    }

    /// As ofertas do catálogo do OpenCode; `None` com servidor antigo, que não as manda.
    fn offered(&self) -> Option<Vec<controls::offers::Offered>> {
        if self.provider != "opencode" { return None; }
        let models: Option<Vec<_>> = self.catalog().iter().filter(|m| m.id != "default")
            .map(|m| Some(controls::offers::Offered { id: m.value(), label: m.label(), offer: m.offer.clone()? })).collect();
        models.filter(|list| !list.is_empty())
    }

    fn offer_step(&mut self, step: controls::offers::Step, cx: &mut Context<Self>) {
        self.offers.apply(step, &self.link.runtime);
        cx.notify();
    }

    /// Linha da lista agrupada do OpenCode, a mesma do seletor da conversa.
    fn offer_row(&self, found: &[controls::offers::Offered], row: controls::offers::Row, cx: &mut Context<Self>) -> AnyElement {
        use crate::app::controls::{offers::{self, favorite_key, Row}, picker};
        let nested = row.nested();
        if let (Some(step), Some(button)) = (row.step(), offers::step_row("new-chat", &row, false)) {
            return offers::nested_row(button.on_click(cx.listener(move |this, _, _, cx| this.offer_step(step.clone(), cx))), nested).into_any_element();
        }
        let Row::Model { label, routes, all, .. } = row else { return div().into_any_element() };
        let shown = &found[routes.iter().copied().find(|&n| found[n].id == self.model).unwrap_or(routes[0])];
        let (favorite, keys) = offers::star_keys(all.iter().map(|&n| favorite_key(&found[n].id)), favorite_key(&shown.id), self.favorites.as_deref().unwrap_or_default());
        let slot = if nested { "nested-" } else { "" };
        let group = SharedString::from(format!("new-chat-star-{slot}{}", shown.id));
        let star = div().when(!favorite, |el| el.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
            .child(picker::star_button(&format!("{slot}{}", favorite_key(&shown.id)), favorite).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                for key in &keys { this.favorites = picker::toggle_star(key.clone(), &this.link.runtime); }
                cx.notify();
            })));
        let name = div().min_w_0().truncate().text_size(px(15.)).font_weight(FontWeight::NORMAL).child(label).into_any_element();
        let row = self.model_row(slot, "", shown.id.clone(), name, Some(offers::model_end(&shown.offer, false, star.into_any_element())), cx);
        offers::nested_row(row, nested).group(group).into_any_element()
    }

    /// Linha de modelo do OpenCode: nos favoritos ela diz o provedor, que no bloco dele já é o título.
    fn opencode_row(&self, model: &ModelOption, in_favorites: bool, name: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        use crate::app::controls::picker;
        let (id, origin, key) = (model.value(), model.origin(), opencode_key(model));
        let favorite = self.favorites.as_ref().is_some_and(|list| list.contains(&key));
        let slot = if in_favorites { "favorite-" } else { "" };
        let group = SharedString::from(format!("new-chat-star-{slot}{id}"));
        let star = div().when(!favorite, |el| el.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
            .child(picker::star_button(&key, favorite).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.favorites = picker::toggle_star(key.clone(), &this.link.runtime);
                cx.notify();
            })));
        let end = picker::row_end(in_favorites.then_some(origin.name), star.into_any_element());
        div().flex_none().group(group).child(self.model_row(slot, "", id, picker::with_free(name, origin.free), Some(end), cx)).into_any_element()
    }

    /// O menu da pílula de modelo, no mesmo desenho do seletor da conversa: os agentes no trilho, a busca e a lista no
    /// meio, o raciocínio ao lado e, embaixo, a velocidade e a permissão; o padrão do servidor fecha o menu.
    pub(super) fn render_model_menu(&self, cx: &mut Context<Self>) -> Div {
        use crate::app::controls::{offers, picker};
        let query = self.menu_filter(cx);
        let found = self.offered();
        // Lista de permissões que deixou de existir (o modo trocou na releitura): volta aos modelos.
        let access_open = self.access_open && self.permissions().is_some();
        let rail = (!self.is_transfer()).then(|| picker::rail_view(PROVIDERS.iter().map(|&p| {
            let available = self.providers.ok().and_then(|m| m.get(p)).is_none_or(|probe| probe.disponivel);
            picker::rail_tab(picker::rail_button(&format!("new-chat-{p}"), self.provider == p, provider_name(p).to_owned(),
                chrome::provider_glyph(p, 18.).into_any_element())
                .disabled(!available || self.creating)
                .on_click(cx.listener(move |this, _, window, cx| this.choose_provider(p, window, cx))), self.provider == p).into_any_element()
        }).collect()));
        let name = |id: &str, label: String, hint: String| div().id(SharedString::from(format!("new-chat-name-{id}"))).min_w_0().truncate()
            .text_size(px(15.)).font_weight(FontWeight::NORMAL).child(label)
            .when(!hint.is_empty(), |el| el.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(hint.clone()).build(window, cx)))
            .into_any_element();
        let list = if access_open {
            let current = self.permission.clone();
            let rows = std::iter::once(String::new()).chain(self.permissions().unwrap_or_default().iter().map(|m| (*m).to_owned()))
                .map(|mode| picker::row_view(SharedString::from(format!("new-chat-permission-{mode}")), "",
                        name(&format!("permission-{mode}"), self.permission_shown(&mode), String::new()), current == mode, false, None, None)
                    .disabled(self.creating)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.scheduled_touch(&["permission_mode"]);
                        (this.permission, this.permission_touched, this.access_open) = (mode.clone(), true, false);
                        this.build_permission_pick(window, cx);
                        cx.notify();
                    }))
                    .into_any_element()).collect();
            div().flex().flex_col().gap(px(2.)).child(popup::title(tr("create_permission"), None)).child(Self::menu_list("new-chat-permission-list", rows))
                .into_any_element()
        } else { match &self.models.value {
            _ if self.models.loading || self.models.value.is_none() => popup::skeleton("new-chat-models", 5).into_any_element(),
            Some(Err(error)) => Self::menu_failure("new-chat-models-error", format!("{}: {error}", tr("create_models_failed")),
                |this, window, cx| this.load_models(window, cx), cx),
            _ if self.provider == "opencode" => {
                let default = tr("create_default");
                let mut rows = Vec::new();
                if wanted(&query, &default, "") {
                    rows.push(self.model_row("", "", String::new(), name("", default, String::new()), None, cx).into_any_element());
                }
                if let Some(found) = &found {
                    let starred = offers::starred(self.favorites.as_deref().unwrap_or_default());
                    for offers::Line { title, row } in offers::lines(found, &self.offers, true, &query, &starred, 0) {
                        rows.extend(title.map(|block| picker::group_title(offers::block_title(block)).into_any_element()));
                        rows.push(self.offer_row(found, row, cx));
                    }
                } else { for (title, models) in opencode_blocks(self.catalog(), self.favorites.as_deref().unwrap_or_default(), &query) {
                    let in_favorites = title.is_none();
                    rows.push(picker::group_title(title.unwrap_or_else(|| tr("picker_favorites"))).into_any_element());
                    for model in models {
                        rows.push(self.opencode_row(model, in_favorites, name(&model.value(), model.label(), model.hint()), cx));
                    }
                } }
                Self::menu_list("new-chat-model-list", rows)
            }
            _ => {
                let provider = self.provider;
                let rows = std::iter::once((String::new(), tr("create_default"), String::new()))
                    .chain(self.catalog().iter().filter(|m| m.id != "default").map(|m| (m.value(), m.label(), m.hint())))
                    .filter(|(id, _, _)| !(self.is_transfer() && provider == "claude" && id.is_empty()))
                    .filter(|(_, label, hint)| wanted(&query, label, hint))
                    .map(|(id, label, hint)| {
                        let name = name(&id, label, hint);
                        self.model_row("", provider, id, name, None, cx).into_any_element()
                    }).collect();
                Self::menu_list("new-chat-model-list", rows)
            }
        } };
        let levels = self.levels();
        let model_label = matched_model(self.catalog(), self.provider, self.proxy_accounts().is_some(), &self.model).map(ModelOption::label)
            .unwrap_or_else(|| tr("create_default"));
        let efforts = if levels.is_empty() { Vec::new() } else {
            std::iter::once(String::new()).chain(levels).map(|level| {
                let label = if level.is_empty() { tr("create_default") } else { level.clone() };
                picker::effort_row(&label, self.effort == level).disabled(self.creating)
                    .on_click(cx.listener(move |this, _, window, cx| { this.model_choice_touched = true; this.wish = None; this.effort = level.clone(); this.build_effort_pick(window, cx); cx.notify(); }))
                    .into_any_element()
            }).collect()
        };
        let routes: Vec<&offers::Offered> = found.iter().flat_map(|found| offers::routes(found, &self.model).into_iter().map(|n| &found[n])).collect();
        let priced = routes.iter().any(|route| offers::priced(&route.offer));
        let names = offers::route_names(&routes.iter().map(|route| (route.id.as_str(), &route.offer)).collect::<Vec<_>>());
        let routes = routes.into_iter().zip(names).map(|(route, name)| {
            let id = route.id.clone();
            offers::route_row("new-chat", &route.id, name, &route.offer, route.id == self.model).disabled(self.creating)
                .on_click(cx.listener(move |this, _, window, cx| this.choose_model(&id, window, cx))).into_any_element()
        }).collect();
        let reasoning = picker::side_view(model_label, routes, priced, efforts);
        let filters = found.as_ref().filter(|_| !access_open).map(|found| offers::filters_view(offers::filters(found, &self.offers).into_iter().map(|filter| {
            offers::filter_button("new-chat", &filter, cx).on_click(cx.listener(move |this, _, _, cx| this.offer_step(offers::Step::Filter(filter.id.clone()), cx)))
        }).collect()));
        let engine = (self.compact && self.provider == "claude").then(|| {
            let body = if self.engines.loading { popup::skeleton("new-chat-engines", 1).into_any_element() }
                else if let Some(Err(error)) = &self.engines.value {
                    Self::menu_failure("new-chat-engines-error", error.clone(), |this, _, cx| this.load_extras(cx), cx)
                } else { div().when_some(self.engine_pick.as_ref(), |el, (pick, _)| el
                    .child(label(tr("create_engine")))
                    .child(Select::new(pick).id("new-chat-engine").disabled(self.creating).accessibility_label(tr("create_engine"))))
                    .into_any_element() };
            div().px_1().py_1().flex().flex_col().gap_2().child(body)
                .when(self.proxy_accounts().is_some(), |el| el.child(self.render_engine_account()))
        });
        // Busca do seletor da conversa: sem caixa, com um traço fino na cor de destaque.
        let search = div().mx(px(4.)).mb(px(6.)).border_b_1().border_color(theme::accent())
            .child(Input::new(&self.menu_query).appearance(false).h(px(40.)).text_size(px(16.)).aria_label(picker::search_label(self.provider))
                .prefix(chrome::small_icon(IconName::Search, 16., theme::faint())));
        let center = div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).px(px(4.)).children(engine)
            .when(!access_open, |el| el.child(search)).children(filters).child(list);
        let access = self.permissions().map(|_| {
            let shown = self.permission_shown(&self.permission);
            Button::new("new-chat-access").ghost().small().selected(access_open).disabled(self.creating)
                .accessibility_label(format!("{}: {shown}", tr("create_permission")))
                .child(div().flex().items_center().gap(px(6.)).text_size(px(13.5)).text_color(theme::muted())
                    .child(chrome::small_icon(IconName::KeyRound, 14., theme::faint())).child(shown)
                    .child(chrome::small_icon(if access_open { IconName::ChevronDown } else { IconName::ChevronUp }, 13., theme::faint())))
                .on_click(cx.listener(|this, _, _, cx| { this.access_open = !(this.access_open && this.permissions().is_some()); cx.notify(); }))
        });
        let footer = access.map(|access| div().mt(px(4.)).pt(px(8.)).px(px(4.)).flex().items_center().gap_2()
            .border_t_1().border_color(theme::border()).child(div().flex_1()).child(access));
        let default = self.render_default_check(cx).map(|check| div().flex().flex_col().gap(px(4.)).child(popup::separator()).child(check.py(px(4.))));
        div().p(px(popup::INSET)).flex().flex_col().gap(px(2.))
            .child(div().flex().min_h(px(300.)).children(rail).child(center).child(reasoning))
            .children(self.render_fast_choice(cx)).children(self.render_engine_context(cx))
            .children(footer).children(default)
    }

    pub(super) fn build_config_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.configs.ok().is_none() { self.config_pick = None; return; }
        // A esgotada fica na lista, apagada; a já escolhida continua clicável (sem outra que sirva, ela fica).
        let choices: Vec<AccountChoice> = self.accounts().map(|c| AccountChoice {
            choice: ModelChoice { id: c.path.clone(), label: c.label.clone(), hint: self.config_hint(c) },
            exhausted: Some(&c.path) != self.config.as_ref() && self.account_exhausted(&c.path),
        }).collect();
        let at = choices.iter().position(|c| Some(&c.choice.id) == self.config.as_ref());
        self.config_pick = Some(picker(choices, at, false, |this, path, window, cx| this.pick_account(path, window, cx), window, cx));
    }

    /// Escolha à mão no menu. A conta a 95% ou mais cede a vez à de mais folga, como no servidor; a linha abaixo das
    /// pílulas deixa abrir nela mesmo assim.
    pub(super) fn pick_account(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        // Escolha à mão vence o atalho que ainda esperava a lista; vindo do atalho, ele já saiu da fila.
        self.wish = None;
        self.scheduled_touch(&["config_dir", "model", "effort", "service_tier", "subagent_model", "permission_mode"]);
        let target = if self.quota_rule_applies() { self.quota_target(Some(&path)) } else { None };
        self.force_account = false;
        self.switched_from = target.as_ref().map(|_| path.clone());
        // O seletor mostra a conta clicada: com a troca, ele é refeito fora do próprio clique.
        if target.is_some() { cx.defer_in(window, |this, window, cx| this.build_config_pick(window, cx)); }
        (self.config, self.account_touched) = (Some(target.unwrap_or(path)), true);
        self.load_models(window, cx);
    }

    /// A troca por cota vale para a conta Claude da tela sem sessão; motor, retomada e agendamento ficam de fora.
    pub(super) fn quota_rule_applies(&self) -> bool {
        self.provider == "claude" && self.engine.is_empty() && self.target().is_none() && !self.scheduled && !self.is_transfer()
    }

    /// A conta de mais folga para `path` a 95% ou mais (`quota_switch`); `None` = fica nela.
    fn quota_target(&self, path: Option<&str>) -> Option<String> {
        let accounts: Vec<_> = self.accounts().map(|c| (c.path.as_str(), c.active, self.quota_of(&format!("claude:{}", c.path)))).collect();
        quota_switch(path, &accounts, chrono::Local::now().timestamp() as f64)
    }

    /// "Abrir nela mesmo assim": volta para a conta que a cota tirou e o pedido leva `force_account`.
    pub(super) fn force_switched_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.switched_from.take() else { return };
        (self.config, self.account_touched, self.force_account) = (Some(path), true, true);
        self.build_config_pick(window, cx);
        self.load_models(window, cx);
    }

    pub(super) fn undo_forced_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.force_account = false;
        if let Some(target) = self.quota_target(self.config.as_deref()) { self.switched_from = self.config.replace(target); }
        self.build_config_pick(window, cx);
        self.load_models(window, cx);
    }

    /// A janela que decide a troca (`quota_switch`): a mais cheia de qualquer tipo, fora as que já viraram.
    fn fullest_window(&self, path: &str) -> Option<(String, f64)> {
        let now = chrono::Local::now().timestamp() as f64;
        self.quota_of(&format!("claude:{path}"))?.windows().filter(|(w, _)| w.reset_ts.is_none_or(|r| r > now))
            .map(|(w, p)| (w.label.clone(), p)).max_by(|a, b| a.1.total_cmp(&b.1))
    }

    pub(super) fn forced_window(&self) -> Option<(String, f64)> {
        if !self.force_account || !self.quota_rule_applies() { return None; }
        self.fullest_window(self.config.as_deref()?)
    }

    /// Abaixo das pílulas: a conta que a cota tirou, com "abrir nela mesmo assim", ou a forçada, com o desfazer.
    /// O aviso da conta cheia: o texto, o uso em destaque, se a conta foi forçada e a ação do link.
    fn account_note_parts(&self) -> Option<(String, String, bool, String)> {
        if !self.quota_rule_applies() { return None; }
        let forced = self.force_account;
        let from = if forced { self.config.clone()? } else { self.switched_from.clone()? };
        let (window_label, pct) = self.fullest_window(&from)?;
        let name = |path: &str| self.accounts().find(|c| c.path == path).map(|c| c.label.clone()).unwrap_or_else(|| basename(path).to_owned());
        let account = name(&from);
        let window = match window_label.as_str() {
            "7d" => tr_shared("cota_janela_7d", &[]),
            "5h" => tr_shared("cota_janela_5h", &[]),
            other => tr_shared("cota_janela_outra", &[("janela", other)]),
        };
        let pct = format!("{}", pct.round());
        let text = if forced {
            tr_shared("new_chat_account_forced_note", &[("conta", &account), ("pct", &pct), ("janela", &window)])
        } else {
            let destination = name(self.config.as_deref()?);
            tr_shared("new_chat_account_force_note", &[("conta", &account), ("pct", &pct), ("janela", &window), ("destino", &destination)])
        };
        let action = if forced { tr_shared("comum_desfazer", &[]) } else { tr_shared("new_chat_account_force_action", &[("conta", &account)]) };
        Some((text, format!("{pct}%"), forced, action))
    }

    fn act_on_account_note(&mut self, forced: bool, window: &mut Window, cx: &mut Context<Self>) {
        if forced { self.undo_forced_account(window, cx) } else { self.force_switched_account(window, cx) }
        cx.notify();
    }

    pub(super) fn render_account_note(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (text, number, forced, action) = self.account_note_parts()?;
        // O uso em vermelho, como no menu de contas.
        let highlights: Vec<_> = text.find(&number).map(|at| (at..at + number.len(),
            gpui_kit::HighlightStyle { color: Some(theme::danger()), ..Default::default() })).into_iter().collect();
        Some(div().id("new-chat-account-note").flex().flex_wrap().items_center().gap_x(px(8.))
            .text_size(px(12.5)).text_color(theme::muted())
            .child(gpui_kit::StyledText::new(text).with_highlights(highlights))
            .child(Button::new("new-chat-account-force").link().xsmall().label(action)
                .on_click(cx.listener(move |this, _, window, cx| this.act_on_account_note(forced, window, cx)))))
    }

    /// Cota lida com a janela de sessão ou de semana cheia e ainda não renovada.
    pub(super) fn account_exhausted(&self, path: &str) -> bool {
        self.quota_of(&format!("claude:{path}")).is_some_and(|q| exhausted(q, chrono::Local::now().timestamp() as f64).is_some())
    }

    pub(super) fn build_engine_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.engines.ok().map(Vec::as_slice).unwrap_or_default();
        if list.is_empty() && self.engine.is_empty() { self.engine_pick = None; return; }
        let choices: Vec<ModelChoice> = std::iter::once(ModelChoice { id: String::new(), label: tr("create_own_account"), hint: String::new() })
            .chain(list.iter().map(|(name, m)| ModelChoice { id: name.clone(), label: m.label.clone().unwrap_or_else(|| name.clone()), hint: m.model.clone() }))
            .collect();
        let at = choices.iter().position(|c| c.id == self.engine);
        self.engine_pick = Some(picker(choices, at, false, |this, name, window, cx| {
            if this.creating || this.engine == name { return; }
            this.scheduled_touch(&["engine", "engine_account", "model", "effort", "service_tier", "subagent_model"]);
            this.engine = name;
            this.model.clear();
            this.effort.clear();
            this.asking = false;
            this.confirming = false;
            this.build_engine_account_pick(window, cx);
            this.load_models(window, cx);
        }, window, cx));
    }

    /// A conta Claude escolhida a 95% ou mais troca sozinha pela de mais folga (`quota_switch`), salvo escolha à mão no menu.
    /// A conversa fechada não passa por aqui: lá o envio fica bloqueado. `true` quando trocou.
    pub(super) fn leave_exhausted_account(&mut self) -> bool {
        // Com o menu de conta aberto, a lista não muda debaixo do clique: fechar ou a próxima cota reavalia.
        if self.is_transfer() || self.account_touched || self.menu.get() == Some(Menu::Account) || self.reopen_config.is_some() || self.creating || self.account_busy
            || self.provider != "claude" || !self.engine.is_empty() || self.target().is_some() { return false; }
        let Some(path) = self.quota_target(self.config.as_deref()) else { return false };
        // A conta mostrada é a que vai no pedido; sem isso o servidor refaz a troca e avisa como se ninguém tivesse escolhido.
        self.switched_from = self.config.replace(path);
        self.account_suggested = true;
        true
    }

    pub(super) fn quota_of(&self, id: &str) -> Option<&QuotaLine> { quota_of(self.quotas.ok()?, id) }

    pub(super) fn receive_extra(&mut self, reply: CreateReply, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            CreateReply::Engines(seq, result) => {
                let list = result.map_err(|e| Hangar::fetch_failure(&e)).and_then(|v| {
                    let map: HashMap<String, Motor> = serde_json::from_value(v.get("motores").cloned().unwrap_or_default()).map_err(|_| tr("invalid_response"))?;
                    let mut list: Vec<(String, Motor)> = map.into_iter().collect();
                    list.sort_by(|a, b| a.0.cmp(&b.0));
                    Ok(list)
                });
                if self.engines.finish(seq, list) {
                    self.build_engine_pick(window, cx);
                    self.build_engine_account_pick(window, cx);
                    if self.provider == "claude" && !self.engine.is_empty() { self.load_models(window, cx); }
                }
            }
            CreateReply::Config(seq, (owner, result)) => {
                if seq != self.jev.seq { return; }
                self.headless_owner = Some(owner);
                if !self.headless_touched && !self.creating {
                    if let Ok(Some(value)) = &result {
                        self.headless = value.pointer("/campos/headless_default/valor").and_then(Value::as_bool).unwrap_or(true);
                        self.restore_saved_permission();
                        self.build_permission_pick(window, cx);
                    } else if let Err(error) = &result { self.error = Some(Hangar::fetch_failure(error)); }
                }
                self.settle_agy_account(window, cx);
                let jev = result.map_err(|e| Hangar::fetch_failure(&e)).map(|v| Jev {
                    key: v.as_ref().and_then(|v| v.pointer("/campos/jev_api_key/definido")).and_then(Value::as_bool).unwrap_or(false),
                    default: v.as_ref().and_then(|v| v.pointer("/campos/jev_padrao/valor")).and_then(Value::as_bool).unwrap_or(false),
                });
                if self.jev.finish(seq, jev) && !self.scheduled_changed.contains("jev") {
                    self.jev_on = self.scheduled_original.as_ref().and_then(|value| value["jev"].as_bool()).unwrap_or_else(|| self.jev.ok().is_some_and(|j| j.default));
                }
            }
            CreateReply::Quotas(seq, result) => {
                let list = result.map_err(|e| Hangar::fetch_failure(&e)).and_then(|v| serde_json::from_value(v).map_err(|_| tr("invalid_response")));
                if !self.quotas.finish(seq, list) { return; }
                if self.is_transfer() { return; }
                // A escolhida antes da cota chegar pode ser uma pasta que não é conta.
                let stale = self.config.as_ref().is_some_and(|path| !self.accounts().any(|c| &c.path == path));
                if stale { self.config = self.fallback_config(); }
                if self.leave_exhausted_account() || stale { self.load_models(window, cx); }
                self.build_config_pick(window, cx);
                self.build_engine_account_pick(window, cx);
            }
            CreateReply::Models(seq, result, remembered, saved) => self.receive_models(seq, result, remembered, saved, window, cx),
            CreateReply::Context(seq, result) => {
                if seq != self.context_seq { return; }
                self.context_busy = false;
                self.context_want = None;
                match result.map(|v| v.get("contexto_estendido").and_then(Value::as_bool)) {
                    Ok(Some(on)) => (self.context_on, self.context_error) = (Some(on), None),
                    Ok(None) => self.context_error = Some(tr("invalid_response")),
                    Err(error) => self.context_error = Some(Hangar::fetch_failure(&error)),
                }
            }
            CreateReply::Account(seq, done) => self.account_done(seq, done, window, cx),
            CreateReply::Spread(of, seq, key, status) => {
                let spread = &mut self.spreads[of as usize];
                if seq != spread.seq { return; }
                if let Some(line) = spread.results.iter_mut().find(|line| line.0 == key) { line.2 = status; }
            }
            _ => {}
        }
    }

    /// Com o Jev na tela, a escolha dele vai para a criação; o que mudou vira o padrão do servidor (`salvarPadraoJev`).
    pub(super) fn jev_choice(&self) -> Option<(bool, bool)> { self.jev.ok().filter(|j| j.key).map(|j| (self.jev_on, self.jev_on != j.default)) }

    // Contexto estendido do Codex: a leitura e a gravação travam o Criar, como o `contextBusy` do web.
    pub(super) fn load_context(&mut self, cx: &mut Context<Self>) {
        self.context_seq += 1;
        let seq = self.context_seq;
        (self.context_busy, self.context_error) = (true, None);
        self.request(cx, move |api, send| Box::pin(async move {
            send(CreateReply::Context(seq, api.server_read(&["harness", "codex", "opcoes"], &[], 8).await)).await
        }));
    }

    /// Saiu do Codex: a leitura em voo não trava mais nada.
    pub(super) fn drop_context(&mut self) { self.context_seq += 1; self.context_busy = false; self.context_want = None; }

    /// Saiu do Codex: a lista de contas em voo cai (senão ela relê catálogo e arquivo do provider novo) e o Codex volta ao
    /// estado de antes de entrar, como a limpeza do efeito do web.
    pub(super) fn drop_codex(&mut self) {
        let seq = self.codex.seq + 1;
        self.codex = Remote::default();
        self.codex.seq = seq;
        (self.codex_account, self.codex_pick, self.codex_touched) = (String::new(), None, false);
    }

    fn toggle_context(&mut self, cx: &mut Context<Self>) {
        let Some(on) = self.context_on.filter(|_| !self.context_busy) else { return };
        self.context_seq += 1;
        let seq = self.context_seq;
        (self.context_busy, self.context_want, self.context_error) = (true, Some(!on), None);
        if self.spreads[SpreadOf::Context as usize].on {
            self.spreads[SpreadOf::Context as usize].write = Some(SpreadWrite::Context(!on));
            self.spread(SpreadOf::Context, None, cx);
        }
        self.request(cx, move |api, send| Box::pin(async move {
            let body = json!({"contexto_estendido": !on});
            send(CreateReply::Context(seq, api.server_send(reqwest::Method::POST, &["harness", "codex", "opcoes"], Some(body), 8).await)).await
        }));
        cx.notify();
    }

    // Conta Claude: "+ conta" e "Apagar". A operação trava a linha inteira; a lista é relida depois, numa fase própria.
    fn deletable(&self) -> Option<String> {
        let selected = self.configs.ok()?.iter().find(|c| Some(&c.path) == self.config.as_ref())?;
        if selected.active { return None; }
        crate::app::accounts::claude_folder_name(&selected.path).map(str::to_owned)
    }

    fn open_account_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.asking, self.confirming, self.notice, self.created_path) = (true, false, None, None);
        self.account_name.update(cx, |input, cx| { input.set_value("", window, cx); input.focus(window, cx); });
        cx.notify();
    }

    pub(super) fn add_account(&mut self, cx: &mut Context<Self>) {
        if self.account_busy { return; }
        let name = self.account_name.read(cx).value().trim().to_owned();
        if name.is_empty() { (self.notice, self.created_path) = (None, None); cx.notify(); return; }
        self.account_seq += 1;
        let seq = self.account_seq;
        (self.account_busy, self.notice) = (true, None);
        self.request(cx, move |api, send| Box::pin(async move {
            let created = api.server_send(reqwest::Method::POST, &["claude-configs"], Some(json!({"nome": name})), 30).await;
            let list = if created.is_ok() { Some(api.server_read(&["claude-configs"], &[], 15).await) } else { None };
            send(CreateReply::Account(seq, AccountDone::Added(created, list))).await
        }));
        cx.notify();
    }

    /// `release`: o servidor leva as sessões para outra conta e encerra os processos presos antes de apagar.
    fn delete_account(&mut self, release: bool, cx: &mut Context<Self>) {
        let (Some(name), Some(path)) = (self.deletable(), self.config.clone()) else { return };
        if self.account_busy { return; }
        self.account_seq += 1;
        let seq = self.account_seq;
        (self.account_busy, self.notice, self.created_path) = (true, None, None);
        let keep = if self.keep_transcripts { "1" } else { "0" };
        self.request(cx, move |api, send| Box::pin(async move {
            let mut query = vec![("keep_transcripts", keep)];
            if release { query.push(("release", "1")); }
            let deleted = api.remove_account(&["claude-configs", &name], &query, 120).await;
            let list = if matches!(deleted, Ok(crate::api::Removed::Done(_))) { Some(api.server_read(&["claude-configs"], &[], 15).await) } else { None };
            send(CreateReply::Account(seq, AccountDone::Deleted(name, path, deleted, list))).await
        }));
        cx.notify();
    }

    /// A lista relida entra como leitura nova: a de um pedido anterior ainda em voo cai.
    fn replace_configs(&mut self, list: Vec<ConfigDir>) {
        let seq = self.configs.start();
        self.configs.finish(seq, Ok(list));
    }

    /// D-003: a conta que ninguém escolheu não vai, e o servidor troca a que estiver a 95% ou mais. A saída
    /// automática da esgotada é essa mesma regra, então também não conta como escolha.
    pub(super) fn requested_config(&self) -> Value {
        if self.account_touched || self.account_suggested || self.target().is_some() { json!(self.config) } else { Value::Null }
    }

    pub(super) fn fallback_config(&self) -> Option<String> {
        self.accounts().find(|c| c.active).or_else(|| self.accounts().next()).map(|c| c.path.clone())
    }

    fn account_done(&mut self, seq: u64, done: AccountDone, window: &mut Window, cx: &mut Context<Self>) {
        if seq != self.account_seq { return; }
        self.account_busy = false;
        if matches!(done, AccountDone::Deleted(..)) { self.holders = None; }
        match done {
            AccountDone::Added(Err(error), _) | AccountDone::Deleted(_, _, Err(error), _) => self.notice = Some((Hangar::fetch_failure(&error), true)),
            // A confirmação continua aberta, agora perguntando se libera o que prende a conta.
            AccountDone::Deleted(_, _, Ok(crate::api::Removed::Held(holders)), _) => self.holders = Some(holders),
            AccountDone::Added(Ok(created), list) => match list.map(configs_of) {
                Some(Ok(list)) => {
                    let path = created.get("path").and_then(Value::as_str).map(str::to_owned);
                    let found = path.filter(|p| list.iter().any(|c| &c.path == p));
                    self.replace_configs(list);
                    match found {
                        Some(path) => {
                            self.asking = false;
                            self.account_name.update(cx, |input, cx| input.set_value("", window, cx));
                            (self.config, self.created_path, self.notice) = (Some(path.clone()), Some(path), Some((tr("create_account_logged_out"), false)));
                            // Conta recém-criada é escolha dela: a cota que chegar depois não a tira daqui.
                            self.account_touched = true;
                            self.build_config_pick(window, cx);
                            self.load_models(window, cx);
                        }
                        None => (self.created_path, self.notice) = (None, Some((tr("create_account_missing"), false))),
                    }
                }
                _ => self.notice = Some((tr("create_account_list_failed"), false)),
            },
            AccountDone::Deleted(name, path, Ok(crate::api::Removed::Done(deleted)), list) => {
                self.confirming = false;
                // A caixa fica travada enquanto o DELETE corre: o valor dela ainda é o que foi pedido.
                let kept = crate::app::accounts::kept_transcripts_notice(&name, self.keep_transcripts, &deleted);
                let key = match list.map(configs_of) {
                    Some(Ok(list)) => { self.replace_configs(list); "create_account_deleted" }
                    // O DELETE deu certo: a pasta não existe mais, então ela sai da lista local mesmo sem a releitura.
                    _ => {
                        let list = self.configs.ok().map(|l| l.iter().filter(|c| c.path != path).cloned().collect()).unwrap_or_default();
                        self.replace_configs(list);
                        "create_account_deleted_list"
                    }
                };
                self.config = self.fallback_config();
                // O que o DELETE confirmou sobre as conversas fica; a falha da releitura vem junto.
                self.notice = Some((match kept {
                    Some(kept) if key == "create_account_deleted" => kept,
                    Some(kept) => format!("{kept} {}", crate::i18n::tr_shared("criar_conta_lista_falhou", &[])),
                    None => tr(key).replace("{nome}", &name),
                }, false));
                self.build_config_pick(window, cx);
                self.load_models(window, cx);
            }
        }
        cx.notify();
    }
}

impl NewSession {
    /// A cota da conta escolhida, uma janela por trecho, com a cor da faixa e o número escrito.
    fn render_quota(&self, id: String, quota: &QuotaLine) -> Stateful<Div> {
        let now = chrono::Local::now().timestamp() as f64;
        let row = div().id(SharedString::from(id)).flex().flex_wrap().gap_x(px(6.)).text_size(px(12.)).text_color(theme::muted());
        match quota.state.as_str() {
            "lida" if quota.windows().next().is_some() => row.children(quota.windows().enumerate().map(|(n, (w, pct))| {
                let color = if pct > QUOTA_FULL { theme::danger() } else if pct > QUOTA_WARN { theme::warning() } else { theme::muted() };
                let reset = until(w.reset_ts, now);
                div().flex().gap(px(6.))
                    .when(n > 0, |el| el.child(div().text_color(theme::faint()).child("·")))
                    .child(div().text_color(color).child(format!("{} {}%", w.label, pct.round())))
                    .when(!reset.is_empty(), |el| el.child(div().text_color(theme::faint()).child(tr("create_quota_resets").replace("{quando}", &reset))))
            })),
            "expirada" | "sem_credencial" => row.child(format!("{} {}", tr("create_quota_none"), tr("create_quota_sign_in"))),
            _ => row.child(format!("{} {}", tr("create_quota_none"),
                if quota.reason.as_deref() == Some("renovacao-falhou") { tr("create_quota_stopped") } else { String::new() }).trim().to_owned()),
        }
    }

    /// A linha da cota de `credential` nos menus da tela sem sessão, só sessão (5h) e semana (7d): as janelas por modelo
    /// ficam no diálogo, onde há largura. Nada enquanto não há leitura.
    pub(super) fn quota_line(&self, id: String, credential: &str) -> Option<AnyElement> {
        let mut quota = self.quota_of(credential)?.clone();
        quota.windows.retain(|w| matches!(w.label.as_str(), "5h" | "7d"));
        Some(self.render_quota(id, &quota).into_any_element())
    }

    /// A conta Claude escolhida para retomar a conversa fechada, quando a cota lida dela tem a janela geral (sessão ou semana)
    /// esgotada: o aviso, com a volta se o servidor a deu. Sem leitura, ou leitura vencida, não bloqueia.
    pub(in crate::app) fn reopen_quota_block(&self) -> Option<String> {
        // Sem caminho (`None`) é a conta do próprio servidor fora da lista: sem cota conhecida, não bloqueia.
        let path = self.reopen_config.clone().flatten()?;
        let now = chrono::Local::now().timestamp() as f64;
        let reset = exhausted(self.quota_of(&format!("claude:{path}"))?, now)?;
        let account = self.configs.ok().and_then(|l| l.iter().find(|c| c.path == path)).map(|c| c.label.clone()).unwrap_or(path);
        let when = until(reset, now);
        use super::super::costs::web_with;
        Some(if when.is_empty() { web_with("conversa_conta_sem_cota", &[("conta", account)]) }
            else { web_with("conversa_conta_sem_cota_volta", &[("conta", account), ("quando", when)]) })
    }

    pub(super) fn render_codex_quota(&self, credential: Option<&str>) -> Option<Stateful<Div>> {
        let quota = self.quota_of(credential?)?;
        Some(self.render_quota("create-codex-quota".into(), quota))
    }

    fn render_engine_account(&self) -> Div {
        let invalid = self.selected_engine().is_some_and(|m| m.cliproxy_error.is_some());
        let pick = self.engine_account_pick.as_ref().map(|(pick, _)| Select::new(pick).id("create-engine-account")
            .placeholder(tr("create_proxy_choose_account")).accessibility_label(tr("create_chatgpt_account"))
            .disabled(self.creating || self.engines.loading || invalid || self.proxy_accounts().is_none_or(|a| a.is_empty())));
        let quota = self.selected_engine().and_then(|m| m.cliproxy_binding.as_ref())
            .and_then(|binding| self.quota_of(&format!("cliproxy-binding:{binding}")))
            .or_else(|| self.proxy_account().and_then(|a| a.binding.as_ref()).and_then(|binding| self.quota_of(&format!("cliproxy-binding:{binding}"))));
        div().flex().flex_col().gap_2()
            .child(label(tr("create_chatgpt_account")))
            .children(pick)
            .when_some(self.selected_engine().and_then(|m| m.cliproxy_bound_account.as_ref()), |el, a|
                el.child(muted(if a.email.is_empty() { a.label.clone() } else { a.email.clone() })))
            .when_some(quota, |el, q| el.child(self.render_quota("create-engine-quota".into(), q)))
            .when(quota.is_none() && self.proxy_account().is_some(), |el| el.child(muted(tr(if self.quotas.loading { "loading" } else { "create_quota_none" }))))
            .when_some(self.quotas.value.as_ref().and_then(|q| q.as_ref().err()), |el, error| el.child(muted(tr("accounts_failed").replace("{reason}", error))))
            .when_some(self.proxy_note(), |el, note| el.child(if invalid { alert("create-engine-account-error", note).into_any_element() } else { muted(note).into_any_element() }))
    }

    pub(super) fn render_claude_account(&self, cx: &mut Context<Self>) -> Div {
        if self.proxy_accounts().is_some() { return self.render_engine_account(); }
        let busy = self.creating || self.account_busy;
        let deletable = self.deletable().filter(|_| !self.asking && !self.confirming);
        let small = |id: &'static str, text: String| Button::new(id).outline().flex_shrink_0().label(text);
        let picker = match (&self.config_pick, self.configs.value.as_ref()) {
            // A falha vem antes do seletor: a leitura que falhou também deixa um seletor vazio.
            (_, Some(Err(error))) if !self.configs.loading => alert("create-configs-error", error.clone()).into_any_element(),
            (Some((pick, _)), _) if !self.configs.loading => Select::new(pick).disabled(busy).accessibility_label(tr("create_claude_account")).into_any_element(),
            _ => muted(tr("loading")).into_any_element(),
        };
        let selected_quota = self.config.as_ref().and_then(|p| self.quota_of(&format!("claude:{p}")));
        let this = cx.entity().downgrade();
        let esc = move |_: &gpui_kit::component::input::Escape, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| { this.asking = false; cx.notify(); });
        };
        let notice = self.notice.clone().filter(|_| self.created_path.is_none() || self.created_path == self.config);
        div().flex().flex_col().gap(px(6.))
            .child(label(tr("create_claude_account")))
            .child(div().flex().items_center().gap(px(8.))
                .child(div().flex_1().min_w_0().child(picker))
                .child(small("create-account-add", if self.account_busy { "…".into() } else { tr("create_add_account") }).disabled(busy)
                    .accessibility_label(tr(if self.account_busy { "create_adding_account_aria" } else { "create_add_account_aria" }))
                    .on_click(cx.listener(|this, _, window, cx| this.open_account_line(window, cx))))
                .when_some(deletable, |el, name| el.child(small("create-account-delete", tr("create_delete")).disabled(busy)
                    .accessibility_label(tr("create_delete_account_aria").replace("{nome}", &name))
                    .on_click(cx.listener(|this, _, _, cx| { (this.confirming, this.keep_transcripts, this.notice, this.holders) = (true, true, None, None); cx.notify(); })))))
            .when_some(selected_quota, |el, q| el.child(self.render_quota("create-claude-quota".into(), q)))
            .children(self.render_account_note(cx))
            .when_some(self.deletable().filter(|_| self.confirming && self.holders.is_none()), |el, name| el.child(div().flex().items_center().gap(px(8.))
                .child(div().flex_1().min_w_0().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal()
                    .child(format!("{} ", tr("create_delete_start"))).child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(name))
                    .child(if self.keep_transcripts { "?".to_owned() } else { format!(" {}", tr("create_delete_end")) })
                    .flex().flex_wrap().gap_x(px(0.)))
                .child(Button::new("create-account-delete-yes").outline().text_color(theme::danger()).border_color(theme::danger())
                    .label(if self.account_busy { "…".into() } else { tr("create_delete") }).disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.delete_account(false, cx))))
                .child(small("create-account-delete-no", tr("create_cancel")).disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| { this.confirming = false; cx.notify(); })))))
            .when_some(self.deletable().filter(|_| self.confirming).zip(self.holders.as_ref()), |el, (name, holders)| {
                let (title, lines) = crate::app::accounts::release_prompt(&name, holders);
                el.child(div().id("create-account-release").flex().flex_col().gap(px(6.)).text_size(px(12.5)).whitespace_normal()
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
                    .children(lines.into_iter().map(|line| div().text_color(theme::muted()).child(line)))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(Button::new("create-account-release-yes").outline().text_color(theme::danger()).border_color(theme::danger())
                            .label(if self.account_busy { "…".into() } else { crate::i18n::tr_shared("contas_liberar_confirmar", &[]) }).disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.delete_account(true, cx))))
                        .child(small("create-account-release-no", tr("create_cancel")).disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| { (this.confirming, this.holders) = (false, None); cx.notify(); })))))
            })
            .when(self.confirming && self.holders.is_none() && self.deletable().is_some(), |el| el.child(
                Checkbox::new("create-account-keep").small().label(crate::i18n::tr_shared("contas_juntar_conversas", &[]))
                    .checked(self.keep_transcripts).disabled(busy)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| { this.keep_transcripts = *checked; cx.notify(); }))))
            .when(self.asking, |el| {
                let ready = !self.account_name.read(cx).value().trim().is_empty();
                el.child(div().id("create-account-line").flex().items_center().gap(px(8.)).on_action(esc)
                    .child(div().flex_1().min_w_0().child(Input::new(&self.account_name).disabled(busy).aria_label(tr("create_account_new_aria"))))
                    .child(small("create-account-new-ok", tr("create_account_create")).disabled(busy || !ready)
                        .on_click(cx.listener(|this, _, _, cx| this.add_account(cx))))
                    .child(small("create-account-new-no", tr("create_cancel")).disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| { this.asking = false; cx.notify(); }))))
            })
            .when_some(notice, |el, (text, error)| el.child(if error { alert("create-account-notice", text) }
                else { div().id("create-account-notice").role(Role::Status).text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(text) }))
    }

    /// Modelo, esforço e permissão lado a lado; cada um some quando não se aplica.
    pub(super) fn render_trio(&self, model_only: bool) -> Option<Div> {
        let busy = self.creating || (self.proxy_accounts().is_some() && !self.engine_ready());
        let field = |id: &'static str, title: String, pick: &Option<Picker>| pick.as_ref().map(|(p, _)| div().flex_1().min_w(px(150.)).flex().flex_col().gap(px(6.))
            .child(label(title.clone())).child(Select::new(p).id(id).disabled(busy).accessibility_label(title)));
        let model = field("create-pick-model", tr("create_model"), &self.model_pick).map(|el| el
            .when(self.models.ok().is_some_and(|c| c.reduced), |el| el.child(div().id("create-models-reduced").role(Role::Status).child(muted(tr("create_models_reduced")))))
            .when_some(self.models.value.as_ref().and_then(|v| v.as_ref().err()), |el, error| el.child(alert("create-models-error",
                if self.proxy_accounts().is_some() { format!("{}: {error}", tr("create_models_failed")) }
                else { tr("create_models_default").replace("{erro}", &format!("{}: {error}", tr("create_models_failed"))) }))));
        let effort_title = tr(if matches!(self.provider, "pi" | "omp") { "create_reasoning" } else { "create_effort" });
        let effort = (!model_only && !self.levels().is_empty()).then(|| field("create-pick-effort", effort_title, &self.effort_pick)).flatten();
        let permission = (!model_only).then(|| self.permissions().and(field("create-pick-permission", tr("create_permission"), &self.permission_pick))).flatten();
        let fields: Vec<Div> = [model, effort, permission].into_iter().flatten().collect();
        (!fields.is_empty()).then(|| div().flex().flex_wrap().items_start().gap(px(12.)).children(fields))
    }

    pub(super) fn render_context(&self, cx: &mut Context<Self>) -> Div {
        let checked = self.context_want.or(self.context_on).unwrap_or(false);
        let state = if self.context_busy { Some(tr(if self.context_want.is_some() { "create_context_saving" } else { "loading" })) } else { None };
        div().flex().flex_col().gap(px(6.))
            .child(div().flex().items_center().gap(px(10.))
                .child(Switch::new("create-context").checked(checked).disabled(self.context_busy || self.context_on.is_none() || self.creating)
                    .label(tr("create_context_title")).on_click(cx.listener(|this, _, _, cx| this.toggle_context(cx))))
                .when_some(state, |el, text| el.child(div().id("create-context-state").role(Role::Status).text_size(px(12.)).text_color(theme::muted()).child(text))))
            .child(muted(tr("create_context_help")))
            .when_some(self.context_error.clone(), |el, error| el.child(alert("create-context-error", error))
                .child(div().child(Button::new("create-context-retry").outline().small().label(tr("create_try_again")).disabled(self.context_busy)
                    .on_click(cx.listener(|this, _, _, cx| { this.load_context(cx); cx.notify(); })))))
            .children(self.render_spread(SpreadOf::Context, cx))
    }

    /// Motor logo abaixo do provedor, como no seletor da conversa: a conta e a lista de modelos dependem dele.
    pub(super) fn render_engine(&self) -> Option<Div> {
        if self.provider != "claude" { return None; }
        let loading = self.engines.loading;
        let problem = self.engines.value.as_ref().and_then(|v| v.as_ref().err()).cloned()
            .or_else(|| self.selected_engine().and_then(|m| m.cliproxy_error.as_ref()).map(|e| tr("create_proxy_error").replace("{reason}", e)));
        let warning = self.selected_engine().filter(|_| problem.is_none()).and_then(|m| m.cliproxy_warning.clone());
        let pick = self.engine_pick.as_ref();
        if pick.is_none() && !loading && problem.is_none() { return None; }
        Some(div().flex().flex_col().gap(px(6.))
            .child(label(tr("create_engine")))
            .when_some(pick, |el, (p, _)| el.child(Select::new(p).id("create-pick-engine").disabled(self.creating || loading)
                .accessibility_label(tr("create_engine"))))
            .when(loading && pick.is_none(), |el| el.child(muted(tr("loading"))))
            .children(warning.map(muted))
            .when_some(problem, |el, problem| el.child(alert("create-engine-error", problem))))
    }

    /// "Mais opções": modelo dos subagentes e Jev, recolhidos, com o valor de cada um no resumo.
    pub(super) fn render_more(&self, cx: &mut Context<Self>) -> Option<Div> {
        // O bastão não leva subagente nem Jev: a rota dele não recebe os dois.
        let subagent = (self.target().is_none() && self.baton.is_none() && self.provider == "claude" && self.engine.is_empty() && !self.catalog().is_empty())
            .then_some(self.subagent_pick.as_ref()).flatten();
        // O retomar não leva o Jev: com uma conversa escolhida, o interruptor seria um controle sem efeito.
        let jev = self.jev_choice().is_some() && self.target().is_none() && self.baton.is_none();
        if subagent.is_none() && !jev { return None; }
        let subagent_label = self.catalog().iter().find(|m| m.value() == self.subagent).map(ModelOption::label)
            .unwrap_or_else(|| if self.subagent.is_empty() { tr("create_subagent_default") } else { self.subagent.clone() });
        let pill = |text: String| div().px(px(8.)).py(px(1.)).rounded_full().border_1().border_color(theme::border()).text_size(px(11.5)).text_color(theme::muted()).child(text);
        let this = cx.entity().downgrade();
        let busy = self.creating || self.engines.loading;
        Some(div().flex().flex_col().gap(px(12.)).px(px(12.)).py(px(10.)).rounded(px(10.)).border_1().border_color(theme::border())
            .child(div().flex().items_center().gap(px(8.)).flex_wrap()
                .child(Disclosure::new("create-more", self.more, tr("create_more"), false)
                    .on_change(move |open, cx| { let _ = this.update(cx, |this, cx| { this.more = open; cx.notify(); }); }))
                .when(!self.more, |el| el
                    .when(subagent.is_some(), |el| el.child(pill(format!("{} {subagent_label}", tr("create_more_subagents")))))
                    .when(jev && self.jev_on, |el| el.child(pill(tr("create_jev"))))))
            .when(self.more, |el| el
                .when_some(subagent, |el, (p, _)| el.child(div().flex().flex_col().gap(px(4.)).child(label(tr("create_subagent")))
                    .child(Select::new(p).disabled(busy).accessibility_label(tr("create_subagent"))).child(muted(tr("create_subagent_help")))))
                .when(jev, |el| el.child(div().flex().flex_col().gap(px(4.))
                    .child(Checkbox::new("create-jev").small().label(tr("create_jev")).checked(self.jev_on).disabled(busy)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| { this.scheduled_touch(&["jev"]); this.jev_on = *checked; cx.notify(); })))
                    .child(muted(tr("create_jev_help")))))))
    }

    pub(super) fn render_omp(&self) -> Div {
        div().flex().flex_col().gap(px(4.)).child(label(tr("create_omp_profile")))
            .child(Input::new(&self.omp).font_family(theme::MONO).disabled(self.creating).aria_label(tr("create_omp_profile")))
    }
}

#[cfg(test)]
mod tests {
    use super::{ModelOption, QuotaLine, exhausted, quota_switch, tr, tr_shared, until};

    #[test]
    fn transfer_models_resolve_a_concrete_default_without_replacing_an_explicit_choice() {
        let models:Vec<ModelOption>=serde_json::from_value(serde_json::json!([{"id":"default"},{"id":"first"},{"id":"preferred"}])).unwrap();
        assert_eq!(super::explicit_transfer_model(&models,"",Some("preferred")),"preferred");
        assert_eq!(super::explicit_transfer_model(&models,"",None),"first");
        assert_eq!(super::explicit_transfer_model(&models,"first",Some("preferred")),"first");
        assert_eq!(super::explicit_transfer_model(&[],"",None),"");
    }

    #[test]
    fn fast_creation_requires_an_advertised_priority_tier() {
        let models: Vec<ModelOption> = serde_json::from_value(serde_json::json!([
            {"id":"supported", "service_tiers":[{"id":"priority"}]},
            {"id":"legacy", "additional_speed_tiers":["fast"]},
            {"id":"hidden-tier", "service_tiers":[{"id":"priority", "hidden":true}]},
            {"id":"standard"}
        ])).unwrap();
        assert_eq!(models.iter().map(ModelOption::supports_fast).collect::<Vec<_>>(), [true,false,false,false]);
    }

    #[test]
    fn fast_creation_never_leaks_between_providers_engines_or_models() {
        let models: Vec<ModelOption> = serde_json::from_value(serde_json::json!([
            {"id":"gpt", "supports_fast":true}, {"id":"other", "supports_fast":false},
            {"id":"codex", "service_tiers":[{"id":"priority"}]}
        ])).unwrap();
        let available = |provider, local, model| super::fast_model_available(&models, provider, local, model);
        assert!(available("claude", true, "gpt"));
        assert!(!available("claude", false, "gpt"));
        assert!(!available("claude", true, "other"));
        assert!(!available("claude", true, "account/gpt"));
        assert!(!available("claude", true, "codex"));
        assert!(!available("claude", true, ""));
        assert!(!available("codex", false, "gpt"));
        assert!(available("codex", false, "codex"));
        for provider in ["pi", "omp", "kimi"] { assert!(!available(provider, true, "gpt")); }
        for tier in ["priority", "default"] {
            assert_eq!(super::creation_tier(Some(tier), true, false, true), Some(tier));
            assert_eq!(super::creation_tier(Some(tier), false, false, true), None);
            assert_eq!(super::creation_tier(Some(tier), true, false, false), None);
        }
        assert_eq!(super::creation_tier(None, true, true, true), None);
        assert_eq!(super::creation_tier(Some("fast"), true, true, true), None);
        assert_eq!(super::creation_tier(Some("ultrafast"), true, true, true), Some("ultrafast"));
        assert_eq!(super::creation_tier(Some("ultrafast"), true, false, true), None, "conta sem Ultra Fast não leva o pedido");
    }

    #[test]
    fn ultrafast_creation_needs_the_account_or_the_codex_tier() {
        let models: Vec<ModelOption> = serde_json::from_value(serde_json::json!([
            {"id":"gpt-pro", "supports_fast":true, "supports_ultrafast":true}, {"id":"gpt-plus", "supports_fast":true},
            {"id":"codex-pro", "service_tiers":[{"id":"priority"}, {"id":"ultrafast"}]}, {"id":"codex-plus", "service_tiers":[{"id":"priority"}]}
        ])).unwrap();
        let ultra = |provider, local, model| super::ultrafast_model_available(&models, provider, local, model);
        assert!(ultra("claude", true, "gpt-pro"));
        assert!(!ultra("claude", false, "gpt-pro"));
        assert!(!ultra("claude", true, "gpt-plus"));
        assert!(ultra("codex", false, "codex-pro"));
        assert!(!ultra("codex", false, "codex-plus"));
    }

    #[test]
    fn proxy_context_matches_base_and_preserves_memory_fast_and_model_changes() {
        let models: Vec<ModelOption> = serde_json::from_value(serde_json::json!([
            {"id":"gpt-one", "supports_fast":true}, {"id":"gpt-two", "supports_fast":true},
            {"id":"other", "supports_fast":false}, {"id":"opus"}, {"id":"opus[1m]"}
        ])).unwrap();
        let model = "gpt-one[1m]";
        assert!(super::selected_model_valid(&models, "claude", true, model));
        assert!(super::fast_model_available(&models, "claude", true, model));
        assert_eq!(super::matched_model(&models, "claude", true, model).unwrap().value(), "gpt-one");
        assert_eq!(super::remembered_choice(&models, "claude", true, (model.into(), "high".into())), (model.into(), "high".into()));
        for (provider, local) in [("claude", false), ("codex", true), ("pi", true)] {
            assert!(!super::selected_model_valid(&models, provider, local, model));
            assert!(!super::fast_model_available(&models, provider, local, model));
        }
        for invalid in ["other[1m]", "account/gpt-one[1m]", "gpt-one[1m][1m]"] {
            assert!(!super::selected_model_valid(&models, "claude", true, invalid));
        }
        let choose = |provider, local, next| super::chosen_model(&models, provider, local, model, next);
        assert_eq!(choose("claude", true, "gpt-two"), "gpt-two[1m]");
        assert_eq!(choose("claude", true, "other"), "other");
        assert_eq!(choose("claude", true, ""), "");
        assert_eq!(choose("claude", false, "gpt-two"), "gpt-two");
        assert_eq!(choose("codex", true, "gpt-two"), "gpt-two");
        assert_eq!(super::matched_model(&models, "claude", false, "opus[1m]").unwrap().value(), "opus[1m]");
        assert_eq!(super::chosen_model(&models, "claude", false, "opus[1m]", "opus"), "opus");
        assert_eq!(super::matched_model(&models[..4], "claude", false, "opus[1m]").map(ModelOption::value), None);
    }

    #[test]
    fn proxy_account_reload_reconfirms_context_and_preserves_explicit_off() {
        let models: Vec<ModelOption> = serde_json::from_value(serde_json::json!([
            {"id":"gpt-one", "supports_fast":true}, {"id":"gpt-two", "supports_fast":true}
        ])).unwrap();
        let reload = |provider, local, current: &str, remembered: &str| super::reloaded_choice(&models, provider, local,
            (current.into(), "high".into()), (remembered.into(), "medium".into()));
        assert_eq!(reload("claude", true, "gpt-one[1m]", "gpt-two"), ("gpt-one[1m]".into(), "high".into()));
        assert_eq!(reload("claude", true, "gpt-one", "gpt-two[1m]"), ("gpt-one".into(), "high".into()));
        assert_eq!(reload("claude", true, "removed[1m]", "gpt-two"), ("gpt-two[1m]".into(), "medium".into()));
        assert_eq!(reload("claude", true, "removed", "gpt-two[1m]"), ("gpt-two".into(), "medium".into()));
        assert_eq!(reload("claude", true, "", "gpt-two[1m]"), ("gpt-two[1m]".into(), "medium".into()));
        assert_eq!(reload("claude", false, "gpt-one[1m]", "gpt-two"), ("gpt-two".into(), "medium".into()));
        assert_eq!(reload("codex", true, "gpt-one[1m]", "gpt-two"), ("gpt-two".into(), String::new()));
        assert_eq!(super::creation_tier(Some("priority"), super::fast_model_available(&models, "claude", true, "gpt-one[1m]"), false, true), Some("priority"));
    }

    #[test]
    fn proxy_account_fallback_skips_invalid_entries_and_preserves_valid_selection() {
        let accounts = serde_json::from_value::<Vec<crate::api::dto::CliProxyAccount>>(serde_json::json!([
            {"account":"", "credential_id":"codex:x", "email":"", "label":"empty"},
            {"account":"broken", "credential_id":"", "email":"", "label":"broken"},
            {"account":"empty-id", "credential_id":"codex:", "email":"", "label":"empty-id"},
            {"account":"wrong", "credential_id":"claude:x", "email":"", "label":"wrong"},
            {"account":"first", "credential_id":"codex:first", "email":"", "label":"first"},
            {"account":"second", "credential_id":"codex:second", "email":"", "label":"second"},
            {"account":"cpa-0123456789ab", "credential_id":"cliproxy:cpa-0123456789ab", "email":"", "label":"solo"},
            {"account":"cpa-empty", "credential_id":"cliproxy:", "email":"", "label":"cpa-empty"}
        ])).unwrap();
        assert_eq!(super::choose_engine_account(&accounts, "cpa-0123456789ab"), Some("cpa-0123456789ab"), "conta só do proxy");
        assert_eq!(super::choose_engine_account(&accounts, "cpa-empty"), Some("first"));
        assert_eq!(super::choose_engine_account(&accounts, ""), Some("first"));
        assert_eq!(super::choose_engine_account(&accounts, "broken"), Some("first"));
        assert_eq!(super::choose_engine_account(&accounts, "removed"), Some("first"));
        assert_eq!(super::choose_engine_account(&accounts, "second"), Some("second"));
        assert_eq!(super::choose_engine_account(&accounts[..4], "first"), None);
        assert_eq!(super::choose_engine_account(&[], "first"), None);
    }

    #[test]
    fn proxy_choices_require_an_exact_account_and_memory_is_scoped_to_it() {
        let motor: super::Motor = serde_json::from_value(serde_json::json!({"model":"gpt-6.1", "cliproxy_accounts":[
            {"account":"default", "credential_id":"codex:/home/.codex", "email":"one@example.com", "label":"One"},
            {"account":"other", "credential_id":"codex:/home/.codex-other", "email":"two@example.com", "label":"Two", "prefix":"other"}
        ]})).unwrap();
        assert!(!super::engine_account_ready(&motor, ""));
        assert!(!super::engine_account_ready(&motor, "missing"));
        assert!(super::engine_account_ready(&motor, "default"));
        assert!(super::engine_account_ready(&motor, "other"));
        let empty: super::Motor = serde_json::from_value(serde_json::json!({"cliproxy_accounts":[]})).unwrap();
        assert!(!super::engine_account_ready(&empty, "default"));
        let invalid: super::Motor = serde_json::from_value(serde_json::json!({"cliproxy_accounts":[
            {"account":"other", "credential_id":"codex:/home/.codex-other", "email":"two@example.com", "label":"Two"}],
            "cliproxy_error":"duplicate account"})).unwrap();
        assert!(!super::engine_account_ready(&invalid, "other"));
        let ordinary: super::Motor = serde_json::from_value(serde_json::json!({"model":"k3"})).unwrap();
        assert!(ordinary.cliproxy_accounts.is_none());
        assert!(super::engine_account_ready(&ordinary, ""));
        let catalog: Vec<ModelOption> = serde_json::from_value(serde_json::json!([{"id":"gpt-base"}])).unwrap();
        assert!(super::selected_model_valid(&catalog, "claude", true, "gpt-base"));
        assert!(!super::selected_model_valid(&catalog, "claude", true, ""));
        assert!(!super::selected_model_valid(&catalog, "claude", true, "other-prefix/gpt-base"));
        assert!(!super::selected_model_valid(&catalog, "claude", true, "removed-model"));
    }

    #[test]
    fn fixed_levels_are_the_new_session_levels_of_each_agent() {
        assert_eq!(super::fixed_levels("claude"), Some(&super::CLAUDE_EFFORTS[..]));
        for provider in ["pi", "omp"] { assert_eq!(super::fixed_levels(provider), Some(&super::PI_EFFORTS[..])); }
        for provider in ["kimi", "antigravity"] { assert_eq!(super::fixed_levels(provider), Some(&[] as &[&str]), "{provider} não escolhe nível"); }
        for provider in ["codex", "opencode"] { assert_eq!(super::fixed_levels(provider), None, "{provider} lê do modelo"); }
    }

    #[test]
    fn remembered_codex_choices_are_scoped_and_never_invent_a_model_or_effort() {
        let models: Vec<ModelOption> = serde_json::from_value(serde_json::json!([
            {"id":"model-a", "efforts":["low","high"]}, {"id":"model-b", "efforts":["medium"]}
        ])).unwrap();
        let remembered = |model: &str, effort: &str| super::remembered_choice(&models, "codex", false, (model.into(), effort.into()));
        assert_eq!(remembered("model-a", "high"), ("model-a".into(), "high".into()));
        assert_eq!(remembered("model-b", "high"), ("model-b".into(), String::new()));
        assert_eq!(remembered("claude-model", "high"), (String::new(), String::new()));
        assert_eq!(remembered("", "high"), (String::new(), String::new()));
        assert_eq!(remembered("model-b", "medium"), ("model-b".into(), "medium".into()));
        let mut remote = super::Remote::<super::Catalog>::default();
        let old = remote.start();
        let current = remote.start();
        assert!(remote.finish(current, Ok(super::Catalog { models, reduced: false })));
        assert!(!remote.finish(old, Ok(super::Catalog { models: Vec::new(), reduced: false })));
        assert_eq!(remote.ok().unwrap().models.len(), 2);
    }

    #[tokio::test]
    async fn config_is_only_requested_for_owner_or_legacy_backend() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for (status, role, owner) in [(200, "guest", false), (200, "owner", true), (404, "", true)] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let api = super::Api::new(&format!("http://{}", listener.local_addr().unwrap()), "test").unwrap();
            let server = tokio::spawn(async move {
                let mut paths = Vec::new();
                let mut replies = vec![(status, serde_json::json!({"role": role}).to_string())];
                if owner { replies.push((200, "{\"campos\":{}}".into())); }
                for (status, body) in replies {
                    let (mut stream, _) = listener.accept().await.unwrap();
                    let mut bytes = vec![0; 4096];
                    let count = stream.read(&mut bytes).await.unwrap();
                    paths.push(String::from_utf8_lossy(&bytes[..count]).lines().next().unwrap().to_owned());
                    let response = format!("HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    stream.write_all(response.as_bytes()).await.unwrap();
                }
                paths
            });
            let (is_owner, config) = super::owner_config(&api).await;
            assert_eq!(is_owner, owner);
            assert_eq!(config.unwrap().is_some(), owner);
            let paths = tokio::time::timeout(std::time::Duration::from_secs(2), server).await.unwrap().unwrap();
            assert!(paths[0].starts_with("GET /api/me "));
            assert_eq!(paths.len(), if owner { 2 } else { 1 });
            if owner { assert!(paths[1].starts_with("GET /api/config ")); }
        }
    }

    #[test]
    fn quota_and_models_read_like_the_web() {
        assert_eq!(until(Some(100. + 35. * 60.), 100.), "35m");
        assert_eq!(until(Some(100. + 130. * 60.), 100.), "2h10");
        assert_eq!(until(Some(100. + 3. * 3600.), 100.), "3h");
        assert_eq!(until(Some(100. + 28. * 3600.), 100.), "1d4h");
        assert_eq!(until(Some(50.), 100.), "");
        let q: QuotaLine = serde_json::from_value(serde_json::json!({"id": "claude:/x", "estado": "lida",
            "janelas": [{"rotulo": "5h", "pct": 42.4}, {"rotulo": "7d", "pct": 18.0}, {"rotulo": "x", "pct": null}]})).unwrap();
        assert_eq!(q.summary(Some(1000.)), "5h 42% · 7d 18%");
        let summary = |reset: f64| serde_json::from_value::<QuotaLine>(serde_json::json!({"id": "claude:/x", "estado": "lida",
            "janelas": [{"rotulo": "5h", "pct": 3.0, "reset_ts": 9000.0}, {"rotulo": "7d", "pct": 2.0, "reset_ts": reset}]})).unwrap().summary(Some(1000.));
        let week = |key: &str, n: &str| format!("5h 3% · 7d 2%, {}",
            tr_shared("ctx_renova_em", &[("tempo", &tr(key).replace("{n}", n))]));
        assert_eq!(summary(1000. + 5.5 * 86_400.), week("accounts_summary_days", "5"));
        assert_eq!(summary(1000. + 86_400.), week("accounts_reset_one_day", ""));
        assert_eq!(summary(1000. + 3600.), week("accounts_reset_less_day", ""));
        assert_eq!(summary(900.), "5h 3% · 7d 2%", "janela que já virou não mostra dias");
        let m: ModelOption = serde_json::from_value(serde_json::json!({"id": "k3", "name": "Kimi K3", "provider": "kimi-coding",
            "context_length": 256000, "images": true})).unwrap();
        assert_eq!((m.value(), m.hint()), ("kimi-coding/k3".to_owned(), "k3 · kimi-coding · 256K · 👁".to_owned()));
    }

    #[test]
    fn opencode_menu_puts_favorites_first_and_searches_by_provider() {
        let models: Vec<ModelOption> = serde_json::from_value(serde_json::json!([
            {"id": "go/qwen", "name": "Qwen", "provider_name": "OpenCode Go", "free": false},
            {"id": "kimi/k3", "name": "K3", "provider_name": "Kimi For Coding"},
            {"id": "go/step", "name": "Step", "provider_name": "OpenCode Go", "free": true},
            {"id": "antigo/m1", "name": "M1"},
        ])).unwrap();
        let shown = |favorites: &[&str], query: &str| {
            let favorites: Vec<String> = favorites.iter().map(|f| (*f).to_owned()).collect();
            super::opencode_blocks(&models, &favorites, query).into_iter()
                .map(|(title, list)| (title.unwrap_or_else(|| "favoritos".into()), list.iter().map(|m| m.label()).collect::<Vec<_>>().join(" "))).collect::<Vec<_>>()
        };
        let pairs = |list: &[(&str, &str)]| list.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect::<Vec<_>>();
        let providers = [("OpenCode Go", "Qwen Step"), ("Kimi For Coding", "K3"), ("antigo", "M1")];
        assert_eq!(shown(&[], ""), pairs(&providers));
        let mut starred = vec![("favoritos", "K3 Qwen")];
        starred.extend(providers);
        assert_eq!(shown(&["opencode:kimi/k3", "codex:gpt", "opencode:go/qwen"], ""), pairs(&starred));
        assert_eq!(shown(&["opencode:kimi/k3"], "for coding"), pairs(&[("Kimi For Coding", "K3")]), "na busca o bloco dos favoritos some");
        assert!(models[2].origin().free && !models[1].origin().free);
    }

    #[test]
    fn exhausted_account_blocks_only_on_a_current_general_window() {
        let quota = |state: &str, windows: serde_json::Value| -> QuotaLine {
            serde_json::from_value(serde_json::json!({"id": "claude:/x", "estado": state, "janelas": windows})).unwrap()
        };
        let now = 1000.;
        // Janela geral cheia bloqueia, com a volta dela.
        assert_eq!(exhausted(&quota("lida", serde_json::json!([{"rotulo": "5h", "pct": 100.0, "reset_ts": 2000.0}])), now), Some(Some(2000.)));
        // Sem volta conhecida ainda bloqueia, sem hora.
        assert_eq!(exhausted(&quota("lida", serde_json::json!([{"rotulo": "7d", "pct": 120.0}])), now), Some(None));
        // Janela por modelo cheia não bloqueia.
        assert_eq!(exhausted(&quota("lida", serde_json::json!([{"rotulo": "7d opus", "pct": 100.0, "reset_ts": 2000.0},
            {"rotulo": "5h", "pct": 40.0}])), now), None);
        // Leitura que não é `lida` não bloqueia.
        assert_eq!(exhausted(&quota("expirada", serde_json::json!([{"rotulo": "5h", "pct": 100.0, "reset_ts": 2000.0}])), now), None);
        // Janela cuja volta já passou não bloqueia.
        assert_eq!(exhausted(&quota("lida", serde_json::json!([{"rotulo": "5h", "pct": 100.0, "reset_ts": 900.0}])), now), None);
        // Duas cheias: volta quando a última voltar; uma vencida e outra cheia: a cheia decide.
        assert_eq!(exhausted(&quota("lida", serde_json::json!([{"rotulo": "5h", "pct": 100.0, "reset_ts": 2000.0},
            {"rotulo": "7d", "pct": 100.0, "reset_ts": 9000.0}])), now), Some(Some(9000.)));
        assert_eq!(exhausted(&quota("lida", serde_json::json!([{"rotulo": "5h", "pct": 100.0, "reset_ts": 500.0},
            {"rotulo": "7d", "pct": 100.0, "reset_ts": 9000.0}])), now), Some(Some(9000.)));
        assert_eq!(exhausted(&quota("lida", serde_json::json!([{"rotulo": "5h", "pct": 99.0, "reset_ts": 2000.0},
            {"rotulo": "7d", "pct": 50.0, "reset_ts": 9000.0}])), now), None);
    }

    #[test]
    fn account_at_95_switches_to_the_roomiest() {
        fn switch(selected: Option<&str>, accounts: &[(&str, bool, Option<&QuotaLine>)]) -> Option<String> { quota_switch(selected, accounts, 1000.) }
        let quota = |windows: serde_json::Value| -> QuotaLine {
            serde_json::from_value(serde_json::json!({"id": "claude:/x", "estado": "lida", "janelas": windows})).unwrap()
        };
        let used = |pct: f64| quota(serde_json::json!([{"rotulo": "7d", "pct": pct}]));
        let full = quota(serde_json::json!([{"rotulo": "5h", "pct": 100.0, "reset_ts": 2000.0}]));
        let busy = quota(serde_json::json!([{"rotulo": "5h", "pct": 70.0}, {"rotulo": "7d", "pct": 80.0}]));
        let free = quota(serde_json::json!([{"rotulo": "5h", "pct": 20.0}, {"rotulo": "7d opus", "pct": 40.0}]));
        let model_full = quota(serde_json::json!([{"rotulo": "7d opus", "pct": 100.0}, {"rotulo": "5h", "pct": 10.0}]));
        // Esgotada: vai para a de mais folga, contando todas as janelas; a sem leitura não entra.
        assert_eq!(switch(Some("/a"), &[("/a", true, Some(&full)), ("/b", false, Some(&busy)), ("/c", false, Some(&free)), ("/d", false, None)]),
            Some("/c".into()));
        // A 97% com outra a 40%: troca.
        assert_eq!(switch(Some("/a"), &[("/a", true, Some(&used(97.))), ("/b", false, Some(&used(40.)))]), Some("/b".into()));
        // Janela por modelo conta, como no servidor.
        assert_eq!(switch(Some("/a"), &[("/a", true, Some(&model_full)), ("/c", false, Some(&free))]), Some("/c".into()));
        // A última leitura guardada de conta expirada também conta.
        let expired: QuotaLine = serde_json::from_value(serde_json::json!({"id": "claude:/a", "estado": "expirada",
            "janelas": [{"rotulo": "5h", "pct": 100.0}]})).unwrap();
        assert_eq!(switch(Some("/a"), &[("/a", true, Some(&expired)), ("/c", false, Some(&free))]), Some("/c".into()));
        // A Pro com mais folga fica atrás de uma maior abaixo do limite, como no servidor.
        let pro: QuotaLine = serde_json::from_value(serde_json::json!({"id": "claude:/p", "estado": "lida", "plano": "pro",
            "janelas": [{"rotulo": "5h", "pct": 0.0}, {"rotulo": "7d", "pct": 10.0}]})).unwrap();
        assert_eq!(switch(Some("/a"), &[("/a", true, Some(&full)), ("/p", false, Some(&pro)), ("/b", false, Some(&busy))]), Some("/b".into()));
        // Mas não serve de destino.
        let expired_low: QuotaLine = serde_json::from_value(serde_json::json!({"id": "claude:/b", "estado": "expirada",
            "janelas": [{"rotulo": "7d", "pct": 10.0}]})).unwrap();
        assert_eq!(switch(Some("/a"), &[("/a", true, Some(&used(97.))), ("/b", false, Some(&expired_low))]), None);
        // Janela que já virou não conta: os 100% guardados são de antes do reset.
        let renewed = quota(serde_json::json!([{"rotulo": "5h", "pct": 100.0, "reset_ts": 500.0}]));
        assert_eq!(switch(Some("/a"), &[("/a", true, Some(&renewed)), ("/c", false, Some(&free))]), None);
        // Todas a 95% ou mais: a de mais folga.
        assert_eq!(switch(Some("/a"), &[("/a", true, Some(&used(99.))), ("/b", false, Some(&used(98.))), ("/c", false, Some(&used(96.)))]),
            Some("/c".into()));
        // Abaixo de 95%: fica.
        assert_eq!(switch(Some("/a"), &[("/a", true, Some(&used(94.))), ("/c", false, Some(&used(10.)))]), None);
        // Nenhuma com mais folga que a escolhida: fica.
        assert_eq!(switch(Some("/a"), &[("/a", true, Some(&used(96.))), ("/b", false, Some(&used(100.))), ("/c", false, Some(&full))]), None);
        assert_eq!(switch(Some("/a"), &[("/a", true, Some(&full)), ("/b", false, Some(&full)), ("/d", false, None)]), None);
        // Sem conta escolhida conhecida: fica.
        assert_eq!(switch(None, &[("/a", true, Some(&full)), ("/c", false, Some(&free))]), None);
        // A desligada da troca automática não é destino.
        let mut off = used(10.);
        off.limit_switch_off = true;
        assert_eq!(switch(Some("/a"), &[("/a", true, Some(&used(97.))), ("/b", false, Some(&off)), ("/c", false, Some(&used(50.)))]), Some("/c".into()));
        // Entre as de destino, vence a de mais folga por hora até o reset: 30% em 9 h contra 60% em 3 dias.
        let week = |pct: f64, hours: f64| quota(serde_json::json!([{"rotulo": "7d", "pct": pct, "reset_ts": 1000. + hours * 3600.}]));
        assert_eq!(switch(Some("/a"), &[("/a", true, Some(&used(97.))), ("/b", false, Some(&week(40., 72.))), ("/c", false, Some(&week(70., 9.)))]),
            Some("/c".into()));
        // Empate fica com a ativa, em qualquer ordem.
        assert_eq!(switch(Some("/a"), &[("/a", false, Some(&full)), ("/c", true, Some(&free)), ("/e", false, Some(&free))]), Some("/c".into()));
        assert_eq!(switch(Some("/a"), &[("/a", false, Some(&full)), ("/e", false, Some(&free)), ("/c", true, Some(&free))]), Some("/c".into()));
    }

    #[test]
    fn spread_result_says_why_each_machine_was_not_applied() {
        use super::{Applied, applied, has_codex, has_engine};
        use crate::api::Failure;
        let refused = |status: u16| Failure { status: Some(status), detail: "HTTP 500".into(), retry_after: None, uncertain: false, code: None };
        assert_eq!(applied(Ok(true)), Applied::Ok);
        assert_eq!(applied(Ok(false)), Applied::Absent);
        assert_eq!(applied(Err(refused(404))), Applied::Old);
        assert_eq!(applied(Err(Failure::local("network_error"))), Applied::Offline);
        assert!(matches!(applied(Err(refused(500))), Applied::Failed(_)));
        let harness = serde_json::json!([{"id": "claude", "instalado": true}, {"id": "codex", "instalado": false}]);
        assert!(!has_codex(&harness));
        assert!(has_codex(&serde_json::json!([{"id": "codex", "instalado": true}])));
        assert!(has_engine(&serde_json::json!({"motores": {"glm": {}}}), "glm"));
        assert!(!has_engine(&serde_json::json!({"motores": {"glm": {}}}), "kimi"));
        let proxy = serde_json::json!({"motores": {"gpt": {"cliproxy_accounts": [{"account": "a1", "credential_id": "codex:/h/.codex", "email": "", "label": ""}]}}});
        assert!(super::has_engine_account(&proxy, "gpt", "a1"));
        assert!(!super::has_engine_account(&proxy, "gpt", "a2"), "conta que só existe na outra máquina não recebe o padrão");
    }
}
