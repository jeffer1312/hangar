//! Cota das sessões de motor. O Claude Code só preenche `rate_limits` falando com a Anthropic; cada
//! provedor expõe a própria cota por HTTP, e o render nunca espera rede: lê um cache em `$TMPDIR`
//! e, velho, dispara `--refresh-usage <motor>` destacado e segue com o que tem.
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::context::Context;
use crate::{files, js};

const TTL_S: f64 = 60.0;
const TTL_MS: i64 = 60_000;
/// Sem prazo, provedor que não responde deixaria uma cópia órfã a cada ciclo de TTL.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);

/// As duas janelas da barra: valor e reset crus, como vieram (nativos ou do cache).
#[derive(Default)]
pub(crate) struct Windows {
    pub(crate) five: Option<Value>,
    pub(crate) five_reset: Option<Value>,
    pub(crate) seven: Option<Value>,
    pub(crate) seven_reset: Option<Value>,
    /// A última leitura falhou: o número mostrado é velho.
    pub(crate) stale: bool,
}

pub(crate) fn cache_path(ctx: &Context, engine: &str) -> PathBuf {
    ctx.tmp.join(format!("hangar-engine-usage-{}.json", file_part(engine)))
}

/// O `replace(/[^\w.-]/g, '_')` do script antigo, que trocava cada unidade UTF-16.
fn file_part(engine: &str) -> String {
    let mut out = String::with_capacity(engine.len());
    for c in engine.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
            out.push(c);
        } else {
            out.extend(std::iter::repeat_n('_', c.len_utf16()));
        }
    }
    out
}

/// Preenche as janelas vazias com o cache do motor. Cada janela vira chip pela distância do reset
/// (⚡ curta, 📅 longa): nem todo provedor tem exatamente 5h/7d. Cache vazio é sem chip.
pub(crate) fn apply(ctx: &Context, engine: &str, windows: &mut Windows) {
    let now = ctx.now_s();
    let path = cache_path(ctx, engine);
    let cache = files::read_json(&path).filter(js::truthy);
    let entries: Vec<Value> = cache.as_ref().and_then(|c| c.get("janelas")?.as_array().cloned()).unwrap_or_default();
    let stamp = js::number(cache.as_ref().and_then(|c| c.get("ts")));
    let mut pending = files::recent_pending(&path, ctx.now_ms, TTL_MS);
    if (cache.is_none() || !(now - stamp <= TTL_S)) && ctx.var("CP_STATUSLINE_NO_REFRESH").is_none() && pending.is_none() {
        // Marca antes (senão cada render subiria uma cópia) e guarda a falha do disparo: um disparo
        // barrado deixaria o número velho com cara de fresco.
        files::mark_pending(&path, ctx.now_ms, None);
        if let Err(error) = (ctx.spawn)(&["--refresh-usage", engine]) {
            let error = format!("spawn: {error}");
            files::mark_pending(&path, ctx.now_ms, Some(&error));
            pending = Some(json!({"erro": error}));
        }
    }
    let failed = |source: Option<&Value>| source.and_then(|s| s.get("erro")).is_some_and(js::truthy);
    if failed(cache.as_ref()) || failed(pending.as_ref()) {
        windows.stale = true;
    }
    for entry in &entries {
        let Some(pct) = entry.get("pct").filter(|pct| pct.is_number()) else { continue };
        let reset = entry.get("reset").filter(|reset| !reset.is_null());
        let short = reset.is_none_or(|reset| js::number(Some(reset)) - now < 86_400.0);
        if short && windows.five.is_none() {
            windows.five = Some(pct.clone());
            windows.five_reset = reset.cloned();
        } else if !short && windows.seven.is_none() {
            windows.seven = Some(pct.clone());
            windows.seven_reset = reset.cloned();
        }
    }
}

/// A cópia destacada: lê a cota do provedor e grava o cache. Kimi Code por `/v1/usages`; OmniRoute
/// pela conexão que atende esta chave. Falha transitória não derruba a cota boa anterior.
pub(crate) fn refresh(ctx: &Context, engine: &str) {
    let Some((base, key)) = engine_entry(ctx, engine) else { return };
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
    let (windows, error) = runtime.block_on(fetch(ctx, &base, &key));
    store(ctx, engine, windows.map(|found| found.into_iter().flatten().collect()), error);
}

/// Grava o resultado da leitura no formato `{ts, janelas, erro?}`, carimbado na hora da gravação.
/// `None`: nenhuma fonte respondeu, e as janelas de antes ficam; uma lista, mesmo vazia, é a resposta.
pub(crate) fn store(ctx: &Context, engine: &str, windows: Option<Vec<Value>>, error: Option<String>) {
    let path = cache_path(ctx, engine);
    let mut body = Map::new();
    body.insert("ts".to_owned(), json!(ctx.current_ms().div_euclid(1000)));
    let failed = windows.is_none();
    let windows = windows.unwrap_or_else(|| files::read_json(&path).and_then(|c| c.get("janelas")?.as_array().cloned()).unwrap_or_default());
    body.insert("janelas".to_owned(), Value::Array(windows));
    if let Some(error) = error.filter(|_| failed) {
        body.insert("erro".to_owned(), Value::String(error));
    }
    let _ = files::write_atomic(&path, Value::Object(body).to_string().as_bytes());
}

/// `base_url` e `api_key` do motor em `engines.json` (`CP_ENGINES_FILE`, senão `~/.claude`).
fn engine_entry(ctx: &Context, engine: &str) -> Option<(String, String)> {
    let path = match ctx.var("CP_ENGINES_FILE") {
        Some(file) => PathBuf::from(file),
        None => ctx.home.as_ref()?.join(".claude").join("engines.json"),
    };
    let engines = files::read_json(&path)?;
    let entry = engines.get(engine)?;
    let base = entry.get("base_url").filter(|v| js::truthy(v))?;
    let key = entry.get("api_key").filter(|v| js::truthy(v))?;
    Some((js::string(base).trim_end_matches('/').to_owned(), js::string(key)))
}

type Found = (Option<Vec<Option<Value>>>, Option<String>);

async fn fetch(ctx: &Context, base: &str, key: &str) -> Found {
    let client = match reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        // A chave nunca vai a outro endereço.
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(client) => client,
        Err(error) => return (None, Some(error.to_string())),
    };
    let source = Source { ctx, client, base, key };
    let mut errors: Vec<String> = Vec::new();
    let mut windows = match source.kimi().await {
        Ok(found) => found,
        Err(error) => {
            errors.push(error);
            None
        }
    };
    if windows.is_none() {
        match source.omniroute().await {
            Ok(found) => windows = found,
            Err(error) => errors.push(error),
        }
    }
    let error = (!errors.is_empty()).then(|| errors.join(" | "));
    (windows, error)
}

struct Source<'a> {
    ctx: &'a Context,
    client: reqwest::Client,
    base: &'a str,
    key: &'a str,
}

impl Source<'_> {
    /// Kimi Code: `limits[]` (a de 300 min é a de 5h) e `usage` (semanal).
    async fn kimi(&self) -> Result<Option<Vec<Option<Value>>>, String> {
        let Some(body) = self.get("/v1/usages").await? else { return Ok(None) };
        let Some(usage) = body.get("usage").filter(|u| js::truthy(u)) else { return Ok(None) };
        let mut windows: Vec<Option<Value>> = match body.get("limits").filter(|limits| js::truthy(limits)) {
            None => Vec::new(),
            Some(Value::Array(limits)) => limits
                .iter()
                .map(|limit| {
                    let detail = limit.get("detail");
                    window(self.ctx, detail.and_then(|d| d.get("limit")), detail.and_then(|d| d.get("used")), detail.and_then(|d| d.get("resetTime")))
                })
                .collect(),
            Some(_) => return Err("limits não é lista".to_owned()),
        };
        windows.push(window(self.ctx, usage.get("limit"), usage.get("used"), usage.get("resetTime")));
        Ok(Some(windows))
    }

    /// OmniRoute: a cota é a do provedor de cima, então precisa da conexão que atende esta chave. Sem
    /// casar a NOSSA chave não segue: o call-log de outra chave mostraria a cota de outra conta.
    async fn omniroute(&self) -> Result<Option<Vec<Option<Value>>>, String> {
        let keys = match self.get("/api/keys").await?.as_ref().and_then(|body| body.get("keys")).filter(|k| js::truthy(k)) {
            None => Vec::new(),
            Some(Value::Array(keys)) => keys.clone(),
            Some(_) => return Err("keys não é lista".to_owned()),
        };
        let mine = keys.iter().find(|entry| {
            entry.get("keyPrefix").filter(|p| js::truthy(p)).is_some_and(|prefix| self.key.starts_with(&js::string(prefix)))
        });
        let Some(mine) = mine else { return Ok(None) };
        let logs = match self.get("/api/usage/call-logs?limit=50").await?.filter(js::truthy) {
            None => Vec::new(),
            Some(Value::Array(logs)) => logs,
            Some(_) => return Err("call-logs não é lista".to_owned()),
        };
        // A ordem do array é detalhe da API: vale o carimbo do próprio log.
        let mut newest: Option<(&Value, f64)> = None;
        for log in &logs {
            let connection = log.get("connectionId").filter(|c| js::truthy(c));
            if connection.is_none() || log.get("apiKeyId") != mine.get("id") {
                continue;
            }
            let at = log.get("timestamp").and_then(Value::as_str).and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok());
            let at = at.map_or(f64::NEG_INFINITY, |moment| moment.timestamp_millis() as f64);
            if newest.is_none_or(|(_, best)| at > best) {
                newest = Some((log, at));
            }
        }
        let Some((log, _)) = newest else { return Ok(None) };
        let connection = js::string(log.get("connectionId").unwrap_or(&Value::Null));
        let quotas = self.get(&format!("/api/usage/{connection}")).await?.and_then(|body| body.get("quotas").cloned());
        let quotas: Vec<Value> = match quotas.filter(js::truthy) {
            Some(Value::Object(map)) => map.into_iter().map(|(_, quota)| quota).collect(),
            Some(Value::Array(list)) => list,
            _ => Vec::new(),
        };
        Ok(Some(
            quotas
                .iter()
                .filter(|quota| js::truthy(quota) && !quota.get("unlimited").is_some_and(js::truthy))
                .map(|quota| window(self.ctx, quota.get("total"), quota.get("used"), quota.get("resetAt")))
                .collect(),
        ))
    }

    /// Corpo JSON da resposta 2xx; outra resposta é `None`, falha de rede ou corpo que não é JSON é erro.
    async fn get(&self, path: &str) -> Result<Option<Value>, String> {
        let response = self
            .client
            .get(format!("{}{path}", self.base))
            .header("Authorization", format!("Bearer {}", self.key))
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|error| error.without_url().to_string())?;
        if !response.status().is_success() {
            return Ok(None);
        }
        let bytes = response.bytes().await.map_err(|error| error.without_url().to_string())?;
        serde_json::from_slice(&bytes).map(Some).map_err(|error| error.to_string())
    }
}

/// `{limit, used, reset}` do provedor para o `{pct, reset}` que os chips desenham.
pub(crate) fn window(ctx: &Context, limit: Option<&Value>, used: Option<&Value>, reset: Option<&Value>) -> Option<Value> {
    let (limit, used) = (js::number(limit), js::number(used));
    if !(limit > 0.0) || !used.is_finite() {
        return None;
    }
    // `Date.parse`: data e hora sem fuso é hora local.
    let at = js::date_parse(ctx, reset);
    let reset = at.is_finite().then(|| (at / 1000.0).floor() as i64);
    Some(json!({"pct": used / limit * 100.0, "reset": reset}))
}
