//! Os dois arquivos que o render publica para outros leitores.
use serde_json::{Value, json};

use crate::context::Context;
use crate::{files, js};

/// `$TMPDIR/harness-cost-<sid>.json` = `{ts, cost_usd}`: o custo real da sessão, que o
/// cost-tracker do ecc lê no lugar da estimativa por tokens. Só fora de motor: lá o preço da
/// Anthropic não vale.
pub(crate) fn write_cost(ctx: &Context, data: &Value) {
    let Some(sid) = data.get("session_id").filter(|sid| js::truthy(sid)) else { return };
    let Some(cost) = data.get("cost").and_then(|cost| cost.get("total_cost_usd")).filter(|cost| cost.is_number()) else { return };
    let body = json!({"ts": ctx.now_s() as i64, "cost_usd": js::number(Some(cost))});
    let _ = files::write_atomic(&ctx.tmp.join(format!("harness-cost-{}.json", js::string(sid))), body.to_string().as_bytes());
}

/// `<config>/.hangar-status/<sid>.json` = `{line, ts, model, effort}`: a linha inteira, sem ANSI nem
/// quebra, que o servidor prefere ao pane (o terminal corta com "…" em cima do par de contexto). O
/// modelo e o esforço em uso deixam a troca terminal ⇄ sem terminal seguir a escolha feita na TUI.
pub(crate) fn write_status(ctx: &Context, data: &Value, line: String, effort: Value) {
    let Some(sid) = data.get("session_id").filter(|sid| js::truthy(sid)) else { return };
    let Some(config) = ctx.config_dir() else { return };
    let dir = config.join(".hangar-status");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let model = js::field(data, &["model", "id"]).cloned().unwrap_or(Value::Null);
    let body = json!({"line": line, "ts": ctx.now_s() as i64, "model": model, "effort": effort});
    let _ = files::write_atomic(&dir.join(format!("{}.json", js::string(sid))), body.to_string().as_bytes());
}
