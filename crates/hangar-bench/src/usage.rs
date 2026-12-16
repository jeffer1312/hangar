//! Uso de cada execução: tokens, custo pela tabela do `hangar-costs` e turnos, lidos do transcript.
//!
//! As linhas saem das mesmas dobras da tela de custos (`ClaudeFold`, `codex::new_fold`, `new_agy_fold`),
//! alimentadas em memória: a bancada não grava no índice de custos do usuário. Modelo, esforço e permissão
//! efetivos vêm do `turn_facts` lendo a conversa inteira como um turno só.
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::Duration;

use hangar_costs::claude::ClaudeFold;
use hangar_costs::collect::list_dir;
use hangar_costs::index::Fold;
use hangar_costs::pricing::{IGNORADOS, Pricing};
use hangar_costs::rows::UsageRow;
use hangar_costs::{codex, session_cost, simple};
use hangar_transcript::Provider;
use hangar_transcript::turn_facts::read_turn;
use serde::Serialize;

use crate::suite::Harness;

/// O harness ainda grava a última resposta logo depois do fim; ler antes perde a linha de uso dela.
pub(crate) const READ_DELAY: Duration = Duration::from_secs(2);

/// Motivo do `invalid` quando o harness rodou com outro esforço.
pub(crate) const EFFORT_NOT_APPLIED: &str = "esforço não aplicado";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Tokens {
    pub(crate) input: i64,
    pub(crate) cache_read: i64,
    pub(crate) cache_write: i64,
    pub(crate) output: i64,
}

/// Custo nulo nunca vira 0: `null_reason` diz por que não há valor.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Cost {
    pub(crate) usd: Option<f64>,
    pub(crate) source: &'static str,
    pub(crate) missing_models: Vec<String>,
    pub(crate) null_reason: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Effective {
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) permission: Option<String>,
    pub(crate) service_tier: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Usage {
    pub(crate) tokens: Tokens,
    /// `all` no Claude (transcript e `subagents/`); `main` no Codex e no agy, cujas conversas filhas ficam de
    /// fora (não há achador delas fora do servidor).
    pub(crate) tokens_scope: &'static str,
    pub(crate) cost: Cost,
    /// Respostas do modelo só na conversa principal, em todos os harness.
    pub(crate) turns: u64,
    /// Vazio quando o `turn_facts` recusa a conversa (grande demais): o esforço fica `Unknown`.
    pub(crate) effective: Effective,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EffortCheck {
    Applied,
    NotApplied,
    /// O transcript não gravou o esforço: não dá para invalidar a execução por ele.
    Unknown,
}

/// Lê o uso de uma execução. `engine`: sessão do Claude em motor, em que a tarifa só vale se o transcript
/// gravou o modelo do provedor. Chamar `READ_DELAY` depois de o agente terminar.
///
/// # Errors
/// Transcript ou subagente ilegível.
pub(crate) fn read(harness: Harness, transcript: &Path, engine: bool, pricing: &Pricing) -> io::Result<Usage> {
    let (rows, turns, provider, scope) = match harness {
        Harness::Claude => {
            let (rows, turns) = claude_rows(transcript)?;
            (rows, turns, Provider::ClaudeHeadless, "all")
        }
        Harness::Codex => {
            let mut fold = feed(transcript, codex::new_fold(transcript))?;
            let turns = fold.responses();
            (fold.close().costs, turns, Provider::Codex, "main")
        }
        Harness::Antigravity => {
            let mut fold = feed(transcript, simple::new_agy_fold(transcript))?;
            let turns = fold.responses();
            (fold.close().costs, turns, Provider::Antigravity, "main")
        }
    };
    // Acima do teto do `turn_facts` o recorte é recusado como dado inválido: tokens e custo continuam valendo.
    let effective = match read_turn(provider, transcript, 0, None) {
        Ok(facts) => Effective { model: facts.model, effort: facts.effort, permission: facts.permission, service_tier: facts.tier.map(|tier| tier_name(&tier)) },
        Err(error) if error.kind() == io::ErrorKind::InvalidData => Effective::default(),
        Err(error) => return Err(error),
    };
    Ok(Usage {
        tokens: sum(&rows),
        tokens_scope: scope,
        cost: cost(rows, engine, pricing),
        turns: u64::try_from(turns).unwrap_or(u64::MAX),
        effective,
    })
}

/// Esforço pedido contra o gravado; sem pedido, qualquer um serve.
pub(crate) fn check_effort(requested: Option<&str>, effective: Option<&str>) -> EffortCheck {
    match (requested, effective) {
        (None, _) => EffortCheck::Applied,
        (Some(_), None) => EffortCheck::Unknown,
        (Some(asked), Some(ran)) if asked.trim().eq_ignore_ascii_case(ran.trim()) => EffortCheck::Applied,
        (Some(_), Some(_)) => EffortCheck::NotApplied,
    }
}

/// Motivo do `invalid` quando o harness rodou noutra velocidade.
pub(crate) const TIER_NOT_APPLIED: &str = "velocidade não aplicada";

/// O nome do transcript no vocabulário da abertura: o Claude grava `standard`/`fast`, o Codex o tier do catálogo.
fn tier_name(tier: &str) -> String {
    match tier.trim().to_ascii_lowercase().as_str() {
        "standard" | "default" | "auto" => "default".to_owned(),
        "fast" | "priority" => "priority".to_owned(),
        other => other.to_owned(),
    }
}

/// A velocidade pedida contra a do transcript; sem a dele, não dá para invalidar.
pub(crate) fn check_tier(requested: hangar_session_open_policy::ServiceTier, effective: Option<&str>) -> EffortCheck {
    match effective {
        None => EffortCheck::Unknown,
        Some(ran) if ran == requested.name() => EffortCheck::Applied,
        Some(_) => EffortCheck::NotApplied,
    }
}

/// Os transcripts dos subagentes de uma conversa do Claude (`<id>/subagents/*.jsonl`), em ordem.
///
/// # Errors
/// Pasta de subagentes ilegível: o uso e a varredura sairiam parciais com cara de completos.
pub(crate) fn subagent_files(transcript: &Path) -> io::Result<Vec<PathBuf>> {
    let listing = list_dir(&transcript.with_extension("").join("subagents"), |name| name.ends_with(".jsonl"), &mut Vec::new());
    match listing.unread.first() {
        Some(path) => Err(io::Error::other(format!("subagente ilegível em {}", path.display()))),
        None => Ok(listing.files),
    }
}

/// O transcript e os subagentes dele, cada um na sua dobra; tokens e custo somam todos. As respostas contam
/// só a conversa principal, para comparar com o Codex e o agy, que não somam as filhas.
fn claude_rows(transcript: &Path) -> io::Result<(Vec<UsageRow>, usize)> {
    let subagents = subagent_files(transcript)?;
    let id = |path: &Path| path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut main = feed(transcript, ClaudeFold::new(id(transcript), false, false))?;
    let turns = main.responses();
    let mut rows = main.close().costs;
    for path in subagents {
        rows.extend(feed(&path, ClaudeFold::new(id(&path), true, true))?.close().costs);
    }
    // Mesmo tratamento das linhas Claude do relatório de custos.
    rows.retain(|row| !IGNORADOS.contains(&hangar_transcript::py::strip(&row.model)));
    for row in &mut rows { row.model = hangar_transcript::py::strip(&row.model).to_owned(); }
    Ok((rows, turns))
}

/// Alimenta a dobra com cada linha do arquivo (a última, sem quebra, também); quem chama conta as respostas
/// e fecha.
fn feed<F: Fold>(path: &Path, mut fold: F) -> io::Result<F> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 { break; }
        fold.line(&line);
    }
    Ok(fold)
}

fn sum(rows: &[UsageRow]) -> Tokens {
    rows.iter().fold(Tokens::default(), |total, row| Tokens {
        input: total.input + row.input,
        cache_read: total.cache_read + row.cache_read,
        cache_write: total.cache_write + row.cache_write,
        output: total.output + row.output,
    })
}

fn cost(mut rows: Vec<UsageRow>, engine: bool, pricing: &Pricing) -> Cost {
    let null = |reason, missing_models| Cost { usd: None, source: "table", missing_models, null_reason: Some(reason) };
    rows.retain(|row| row.input != 0 || row.output != 0 || row.cache_write != 0 || row.cache_read != 0);
    if rows.is_empty() { return null("no_usage", Vec::new()); }
    for row in &mut rows {
        // Motor com conta fixa pede `<prefixo da conta>/<modelo>`: o preço é o do modelo.
        if pricing.rate_for(&row.model).is_none()
            && let Some((_, model)) = row.model.rsplit_once('/')
            && pricing.rate_for(model).is_some()
        {
            row.model = model.to_owned();
        }
    }
    // Em motor, modelo da Anthropic no transcript é o apelido que o Claude Code mostra, não o que rodou.
    if engine && rows.iter().any(|row| row.model == "?" || pricing.canonizar(&row.model).starts_with("claude")) {
        return null("engine_model_unknown", Vec::new());
    }
    let estimate = session_cost::estimate_rows(rows, pricing);
    match estimate.cost_usd {
        Some(usd) => Cost { usd: Some(usd), source: "table", missing_models: Vec::new(), null_reason: None },
        None => null("missing_models", estimate.missing_models),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::io::Write;

    fn write_lines(path: &Path, lines: &[Value]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut file = File::create(path).unwrap();
        for line in lines { writeln!(file, "{line}").unwrap(); }
    }

    /// Sem `models.dev.json` na pasta, vale o snapshot embutido.
    fn snapshot_pricing() -> (tempfile::TempDir, Pricing) {
        let dir = tempfile::tempdir().unwrap();
        let pricing = Pricing::load(dir.path());
        (dir, pricing)
    }

    fn claude_line(request: &str, id: &str, model: &str, usage: Value) -> Value {
        json!({"type": "assistant", "timestamp": "2026-12-14T12:00:00.000Z", "requestId": request, "effort": "high",
            "cwd": "/tmp/x", "message": {"id": id, "model": model, "role": "assistant", "content": [], "usage": usage}})
    }

    fn usage(input: i64, read: i64, output: i64) -> Value {
        json!({"input_tokens": input, "cache_read_input_tokens": read, "cache_creation_input_tokens": 0, "output_tokens": output})
    }

    fn close_to(a: f64, b: f64) -> bool { (a - b).abs() < 1e-9 }

    #[test]
    fn claude_sums_the_subagent_but_counts_only_the_main_responses() {
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("proj/sessao.jsonl");
        write_lines(&transcript, &[
            // Fork: a cópia da última resposta do pai já foi contada no transcript dele.
            json!({"type": "fork-context-ref", "timestamp": "2026-12-14T11:58:00.000Z"}),
            claude_line("req_0", "msg_0", "claude-opus-5-5", usage(7, 7, 7)),
            json!({"type": "user", "permissionMode": "bypassPermissions", "timestamp": "2026-12-14T11:59:00.000Z",
                "message": {"role": "user", "content": "faça"}}),
            claude_line("req_1", "msg_1", "claude-opus-5-5", usage(10, 1000, 100)),
            // A mesma resposta em outra linha (outro bloco de conteúdo): não soma de novo.
            claude_line("req_1", "msg_1", "claude-opus-5-5", usage(10, 1000, 100)),
            claude_line("req_2", "msg_2", "claude-opus-5-5", usage(5, 2000, 50)),
        ]);
        write_lines(&dir.path().join("proj/sessao/subagents/agent-a.jsonl"), &[
            claude_line("req_3", "msg_3", "claude-opus-5-5", usage(1, 500, 20)),
        ]);
        let (_p, pricing) = snapshot_pricing();

        let usage = read(Harness::Claude, &transcript, false, &pricing).unwrap();

        assert_eq!(usage.tokens, Tokens { input: 16, cache_read: 3500, cache_write: 0, output: 170 });
        // Duas respostas da conversa principal; a do subagente soma tokens, não turnos.
        assert_eq!(usage.turns, 2);
        assert_eq!(usage.tokens_scope, "all");
        // Opus 5.5: entrada 4, saída 20, cache lido 0,2 por milhão.
        let expected = (16.0 * 4.0 + 170.0 * 20.0 + 3500.0 * 0.2) / 1e6;
        assert!(close_to(usage.cost.usd.unwrap(), expected), "{:?}", usage.cost);
        assert_eq!(usage.cost.null_reason, None);
        assert_eq!(usage.effective, Effective {
            model: Some("claude-opus-5-5".into()), effort: Some("high".into()), permission: Some("bypassPermissions".into()),
            service_tier: None,
        });
    }

    #[test]
    fn codex_counts_each_response_once_and_ignores_the_running_total() {
        let dir = tempfile::tempdir().unwrap();
        let rollout = dir.path().join("rollout-x.jsonl");
        let record = |response: &str, input: i64, cached: i64, output: i64, turn_total: i64| json!({
            "timestamp": "2026-12-14T12:00:01.000Z", "type": "token_usage_record",
            "payload": {"thread_id": "t1", "turn_id": "turn1", "response_id": response, "model": "gpt-6.2-sol",
                "usage": {"input_tokens": input, "cached_input_tokens": cached, "cache_write_input_tokens": 0, "output_tokens": output},
                "turn_token_usage": {"input_tokens": turn_total, "cached_input_tokens": 0, "cache_write_input_tokens": 0, "output_tokens": 0}}});
        // Total acumulado da conversa, como o Codex grava depois de cada resposta.
        let count = |input: i64, cached: i64, output: i64| json!({"timestamp": "2026-12-14T12:00:02.000Z", "type": "event_msg",
            "payload": {"type": "token_count", "info": {"total_token_usage": {"input_tokens": input, "cached_input_tokens": cached,
                "cache_write_input_tokens": 0, "output_tokens": output, "total_tokens": input + output}}}});
        write_lines(&rollout, &[
            json!({"timestamp": "2026-12-14T12:00:00.000Z", "type": "session_meta", "payload": {"id": "t1", "cwd": "/tmp/x"}}),
            json!({"timestamp": "2026-12-14T12:00:00.500Z", "type": "turn_context", "payload": {"turn_id": "turn1",
                "model": "gpt-6.2-sol", "effort": "high", "sandbox_policy": {"type": "danger-full-access"}}}),
            record("resp_1", 1000, 800, 30, 1000),
            count(1000, 800, 30),
            // Registro repetido da mesma resposta.
            record("resp_1", 1000, 800, 30, 1000),
            record("resp_2", 2000, 1900, 70, 3000),
            count(3000, 2700, 100),
        ]);
        let (_p, pricing) = snapshot_pricing();

        let usage = read(Harness::Codex, &rollout, false, &pricing).unwrap();

        assert_eq!(usage.tokens, Tokens { input: 300, cache_read: 2700, cache_write: 0, output: 100 });
        assert_eq!(usage.turns, 2);
        assert_eq!(usage.tokens_scope, "main");
        // Sol 6.2: entrada 2, saída 10, cache lido 0,1 por milhão.
        let expected = (300.0 * 2.0 + 100.0 * 10.0 + 2700.0 * 0.1) / 1e6;
        assert!(close_to(usage.cost.usd.unwrap(), expected), "{:?}", usage.cost);
        assert_eq!(usage.effective.model.as_deref(), Some("gpt-6.2-sol"));
        assert_eq!(usage.effective.effort.as_deref(), Some("high"));
        assert_eq!(usage.effective.permission.as_deref(), Some("danger-full-access"));
    }

    #[test]
    fn engine_prices_the_provider_model_and_refuses_the_anthropic_alias() {
        let dir = tempfile::tempdir().unwrap();
        let (_p, pricing) = snapshot_pricing();
        let run = |name: &str, model: &str| {
            let transcript = dir.path().join(format!("proj/{name}.jsonl"));
            write_lines(&transcript, &[claude_line("r", "m", model, usage(0, 1000, 10))]);
            read(Harness::Claude, &transcript, true, &pricing).unwrap().cost
        };
        let expected = (10.0 * 10.0 + 1000.0 * 0.1) / 1e6;

        let provider = run("provedor", "gpt-6.2-sol");
        assert!(close_to(provider.usd.unwrap(), expected), "{provider:?}");
        let prefixed = run("prefixo", "conta-1/gpt-6.2-sol");
        assert!(close_to(prefixed.usd.unwrap(), expected), "{prefixed:?}");
        let alias = run("apelido", "claude-opus-5-5");
        assert_eq!((alias.usd, alias.null_reason), (None, Some("engine_model_unknown")));
    }

    #[test]
    fn model_without_rate_leaves_the_cost_null_with_the_model() {
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("proj/s.jsonl");
        write_lines(&transcript, &[claude_line("r", "m", "modelo-sem-tarifa-x", usage(1, 1, 1))]);
        let (_p, pricing) = snapshot_pricing();

        let cost = read(Harness::Claude, &transcript, false, &pricing).unwrap().cost;

        assert_eq!(cost.usd, None);
        assert_eq!(cost.null_reason, Some("missing_models"));
        assert_eq!(cost.missing_models, vec!["modelo-sem-tarifa-x".to_owned()]);
    }

    #[test]
    fn tier_check_reads_both_vocabularies() {
        use hangar_session_open_policy::ServiceTier;
        assert_eq!(check_tier(ServiceTier::Default, Some(&tier_name("standard"))), EffortCheck::Applied);
        assert_eq!(check_tier(ServiceTier::Default, Some(&tier_name("ultrafast"))), EffortCheck::NotApplied);
        assert_eq!(check_tier(ServiceTier::Priority, Some(&tier_name("fast"))), EffortCheck::Applied);
        assert_eq!(check_tier(ServiceTier::Default, None), EffortCheck::Unknown);
    }

    #[test]
    fn effort_check_compares_what_ran_with_what_was_asked() {
        assert_eq!(check_effort(Some("high"), Some("high")), EffortCheck::Applied);
        assert_eq!(check_effort(Some("high"), Some("medium")), EffortCheck::NotApplied);
        assert_eq!(check_effort(Some("high"), None), EffortCheck::Unknown);
        assert_eq!(check_effort(None, Some("low")), EffortCheck::Applied);
    }

    #[test]
    fn antigravity_counts_the_main_conversation_responses() {
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("transcript_full.jsonl");
        let response = |input: i64, output: i64| json!({"type": "PLANNER_RESPONSE", "created_at": "2026-12-14T12:00:00.000Z",
            "model": "gemini-4-neon-high", "input_tokens": input, "cache_read_tokens": 0, "output_tokens": output});
        write_lines(&transcript, &[
            response(100, 10),
            // Versão antiga, sem tokens: não é resposta contável.
            json!({"type": "PLANNER_RESPONSE", "created_at": "2026-12-14T12:00:01.000Z", "model": "gemini-4-neon-high",
                "input_tokens": null, "cache_read_tokens": null, "output_tokens": null}),
            response(200, 20),
        ]);
        let (_p, pricing) = snapshot_pricing();

        let usage = read(Harness::Antigravity, &transcript, false, &pricing).unwrap();

        assert_eq!(usage.tokens, Tokens { input: 300, cache_read: 0, cache_write: 0, output: 30 });
        assert_eq!(usage.turns, 2);
        assert_eq!(usage.tokens_scope, "main");
        assert_eq!(usage.effective.effort.as_deref(), Some("high"));
    }
}
