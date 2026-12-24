//! Assinatura da lista para não reemitir sem mudança visível (`sse.py`, `_list_sig`).
use std::sync::LazyLock;

use hangar_api::session::{ContextUse, SessionRow};
use regex::Regex;
use serde_json::{json, Value};

use crate::transcript::pyjson;

static MODEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"🤖\s*([^(│]+)").unwrap());
static EFFORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"🤖[^(│]*\(([^)│]*)\)").unwrap());
static H5: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"⚡[^│]*?(\d+)\s*%").unwrap());
static D7: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"📅[^│]*?(\d+)\s*%").unwrap());
static CTX_SEG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"💬([^│]*)").unwrap());
static PAIR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([\d.,]+)\s*([kKmM])?\s*/\s*([\d.,]+)\s*([kKmM])?").unwrap());
static LABELED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bctx\s*([\d.,]+)\s*([kKmM])?\s*/\s*([\d.,]+)\s*([kKmM])?").unwrap());

fn num(x: &str, unit: Option<&str>) -> f64 {
    let mult = match unit.map(str::to_ascii_lowercase).as_deref() {
        Some("k") => 1e3,
        Some("m") => 1e6,
        _ => 1.0,
    };
    // ponytail: dígito Unicode fora do ASCII casa no `\d` e o float() do Python o aceita; aqui vira 0.
    x.replace(',', "").parse::<f64>().map_or(0.0, |v| v * mult)
}

/// Redução estável da statusline: modelo, contexto em baldes de 5%, ⚡5h%, 📅7d% e esforço.
/// Relógio e custo ficam de fora: mudam a cada captura.
pub fn status_sig(s: Option<&str>) -> Value {
    let Some(s) = s.filter(|s| !s.is_empty()) else { return Value::Null };
    let mut ctx = Value::Null;
    if let Some(seg) = CTX_SEG.captures(s) {
        let seg = seg.get(1).unwrap().as_str();
        // O par rotulado "ctx x/y" (Pi, Kimi) vence; senão, com dois pares ou mais (Claude), o último
        // é uso/janela.
        let pairs: Vec<_> = PAIR.captures_iter(seg).collect();
        let many = pairs.len() >= 2;
        let target = LABELED.captures(seg).or_else(|| pairs.into_iter().last().filter(|_| many));
        if let Some(c) = target {
            let g = |i| c.get(i).map(|m| m.as_str());
            let total = num(g(3).unwrap(), g(4));
            if total > 0.0 {
                // round() do Python: metade vai para o par.
                ctx = json!((num(g(1).unwrap(), g(2)) / total * 20.0).round_ties_even() as i64);
            }
        }
    }
    let group = |re: &Regex| re.captures(s).map(|c| c[1].to_owned());
    json!([
        group(&MODEL).map(|m| m.trim().to_owned()),
        ctx,
        group(&H5),
        group(&D7),
        group(&EFFORT).map(|m| m.trim().to_owned()),
    ])
}

/// Contexto em baldes de 5%, como o da statusline.
pub fn context_sig(ctx: Option<&ContextUse>) -> Option<u64> {
    ctx.filter(|c| c.window > 0).map(|c| c.used * 20 / c.window)
}

/// `json.dumps` da tupla por linha do Python, byte a byte. Ignora `last_activity`: muda a cada
/// escrita do transcript e reemitiria a lista sem nada visível mudar.
pub fn list_sig<'a>(rows: impl IntoIterator<Item = &'a SessionRow>) -> String {
    let items: Vec<Value> = rows
        .into_iter()
        .map(|i| {
            let mut sig = row_sig(i);
            // Só a linha com formulário leva o ID dele (formulário novo com a mesma pergunta também sai);
            // as demais seguem byte a byte com o Python.
            if let (Value::Array(items), Some(id)) = (&mut sig, i.ask_form.as_ref().and_then(|form| form.get("interaction_id"))) { items.push(id.clone()); }
            // Só no Rust: vazio deixa a assinatura byte a byte com a do Python.
            if let (Value::Array(items), false) = (&mut sig, i.plugin_tool_servers.is_empty()) { items.push(json!(i.plugin_tool_servers)); }
            if let (Value::Array(items), Some(parent)) = (&mut sig, i.linked_by.as_ref()) { items.push(json!({"linked_by": parent})); }
            if let (Value::Array(items), Some(parent)) = (&mut sig, i.orphaned_from.as_ref()) { items.push(json!({"orphaned_from": parent})); }
            if let (Value::Array(items), true) = (&mut sig, i.subagent) { items.push(json!({"subagent": true, "opened_as": i.opened_as})); }
            if let (Value::Array(items), Some(owner)) = (&mut sig, i.pair_owner.as_ref()) { items.push(json!({"pair_owner": owner})); }
            if let (Value::Array(items), Some(lead)) = (&mut sig, i.pair_lead.as_ref()) { items.push(json!({"pair_lead": lead})); }
            if let (Value::Array(items), Some(tag)) = (&mut sig, i.pair_tag.as_ref()) { items.push(json!({"pair_tag": tag})); }
            if let (Value::Array(items), Some(tool)) = (&mut sig, i.current_tool.as_ref()) { items.push(json!({"current_tool": tool})); }
            if let (Value::Array(items), Some(name)) = (&mut sig, i.rename_suggestion.as_ref()) { items.push(json!({"rename_suggestion": name, "weak": i.rename_weak})); }
            if let (Value::Array(items), Some(text)) = (&mut sig, i.description.as_ref()) { items.push(json!({"description": text})); }
            if let (Value::Array(items), Some(text)) = (&mut sig, i.description_suggestion.as_ref()) { items.push(json!({"description_suggestion": text})); }
            if let (Value::Array(items), true) = (&mut sig, i.hidden_from_list) { items.push(json!({"hidden_from_list": true})); }
            if let (Value::Array(items), true) = (&mut sig, i.asleep) { items.push(json!({"asleep": true, "wake": i.wake_surface})); }
            if let (Value::Array(items), Some(handoff)) = (&mut sig, i.handoff.as_ref()) { items.push(json!({"handoff": handoff})); }
            if let (Value::Array(items), true) = (&mut sig, i.auto_continue_off) { items.push(json!({"auto_continue_off": true})); }
            if let (Value::Array(items), Some(mark)) = (&mut sig, i.scheduled.as_ref()) { items.push(json!({"scheduled": mark})); }
            if let (Value::Array(items), false) = (&mut sig, i.ports.is_empty()) { items.push(json!({"ports": i.ports})); }
            if let (Value::Array(items), true) = (&mut sig, i.queue_waiting > 0) { items.push(json!({"queue_waiting": i.queue_waiting})); }
            if let (Value::Array(items), true) = (&mut sig, i.awaiting_reply) { items.push(json!({"awaiting_reply": true})); }
            if let (Value::Array(items), true) = (&mut sig, i.awaiting_parent) { items.push(json!({"awaiting_parent": true})); }
            if let (Value::Array(items), Some(ask)) = (&mut sig, i.owner_ask.as_ref()) { items.push(json!({"owner_ask": ask})); }
            if let (Value::Array(items), true) = (&mut sig, i.subagents_running > 0) { items.push(json!({"subagents": i.subagents_running, "since": i.subagents_since})); }
            if let (Value::Array(items), Some(at)) = (&mut sig, i.context.and_then(|c| c.compact_at)) { items.push(json!({"compact_at": at})); }
            if let (Value::Array(items), true) = (&mut sig, i.context.is_some_and(|c| c.compact_auto)) { items.push(json!({"compact_auto": true})); }
            // O app prefere estes à statusline: sem eles aqui, o valor velho venceria a linha nova. Custo trabalhando
            // em faixas de 10 centavos (cada resposta muda o centavo e a lista inteira sairia a cada uma); parada, no
            // centavo, para o valor final chegar.
            if let (Value::Array(items), Some(effort)) = (&mut sig, i.effort.as_ref()) { items.push(json!({"effort": effort})); }
            if let (Value::Array(items), Some(cost)) = (&mut sig, i.cost_usd) {
                let per_dollar = if i.state == "working" { 10 } else { 100 };
                items.push(json!({"cost": (cost * f64::from(per_dollar)).floor() as i64, "per_dollar": per_dollar}));
            }
            if let (Value::Array(items), false) = (&mut sig, i.usage_windows.is_empty()) { items.push(json!({"usage_windows": i.usage_windows})); }
            sig
        })
        .collect();
    pyjson::dumps_unicode(&Value::Array(items), false)
}

fn row_sig(i: &SessionRow) -> Value {
    let label = if i.provider == "codex" && !i.tracked {
        json!(i.label)
    } else {
        json!(i.label.as_deref().is_some_and(|l| !l.is_empty()))
    };
    json!([
                i.name, i.cwd, i.branch, i.git_cwd, i.worktree_gone, i.git_dirty,
                i.git_ahead, i.git_behind, i.git_added, i.git_removed,
                i.state, i.tracked, i.headless, i.jsonl, i.question, i.stalled, i.limited,
                i.lifecycle_id, i.transfer_id, i.transfer_phase, i.interaction_id,
                i.last_reply, i.last_reply_at, i.pending_questions,
                i.limit_reset, i.then_target, status_sig(i.status_line.as_deref()),
                context_sig(i.context.as_ref()), i.model, label, i.startup_steps,
                i.loop_status, i.loop_iter, i.engine, i.conta, i.codex_service_tier,
                i.plan_name, i.plan_done, i.plan_total, i.plan_task, i.plan_task_total, i.plan_complete,
                i.plan_tasks.as_deref().unwrap_or_default(),
                i.plan_hidden, i.problema, i.provider, i.shared, i.owner, i.orq_arbiter,
                i.pair_peers, i.pair_gid, i.pair_task,
                // Mesmo número de campos do `_list_sig` do Python; a lista com nível só existe no Rust.
                match &i.pair_externals { Some(all) => json!(all), None => json!(i.pair_external) },
            ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_identical_question_changes_signature_when_interaction_id_changes() {
        let mut row: SessionRow = serde_json::from_value(json!({"name":"s","interaction_id":"a"})).unwrap();
        let first = list_sig(&[row.clone()]);
        row.interaction_id = Some("b".into());
        assert_ne!(first, list_sig(&[row]));
    }

    /// A filha que perde o pai muda só esse campo: sem ele na assinatura, "sem pai" não chegaria à tela.
    #[test]
    fn orphaned_from_alone_changes_the_signature() {
        let mut row: SessionRow = serde_json::from_value(json!({"name": "filha"})).unwrap();
        let before = list_sig(&[row.clone()]);
        row.orphaned_from = Some("pai".into());
        let after = list_sig(&[row.clone()]);
        assert_ne!(before, after);
        let items: Value = serde_json::from_str(&after).unwrap();
        assert_eq!(items[0].as_array().unwrap().last(), Some(&json!({"orphaned_from": "pai"})));
        row.orphaned_from = Some("outro".into());
        assert_ne!(after, list_sig(&[row]), "outro pai, outra assinatura");
    }

    #[test]
    fn plugin_tool_servers_enter_the_signature_only_when_present() {
        let mut row: SessionRow = serde_json::from_value(json!({"name": "s"})).unwrap();
        let empty: Value = serde_json::from_str(&list_sig(&[row.clone()])).unwrap();
        row.plugin_tool_servers = vec!["pmedico".into()];
        let with: Value = serde_json::from_str(&list_sig(&[row.clone()])).unwrap();
        let len = |v: &Value| v[0].as_array().unwrap().len();
        assert_eq!(len(&with), len(&empty) + 1);
        assert_eq!(with[0].as_array().unwrap().last(), Some(&json!(["pmedico"])));
    }

    #[test]
    fn effort_and_cost_change_the_signature_and_only_when_present() {
        let mut row: SessionRow = serde_json::from_value(json!({"name": "s"})).unwrap();
        let bare = list_sig(&[row.clone()]);
        row.effort = Some("high".into());
        let high = list_sig(&[row.clone()]);
        assert_ne!(bare, high);
        row.cost_usd = Some(1.234);
        let cost = list_sig(&[row.clone()]);
        assert_ne!(high, cost);
        row.cost_usd = Some(1.239);
        assert_eq!(cost, list_sig(&[row.clone()]), "parada, menos de um centavo não reemite");
        row.cost_usd = Some(1.25);
        assert_ne!(cost, list_sig(&[row.clone()]), "parada, o centavo reemite");
        row.state = "working".into();
        let working = list_sig(&[row.clone()]);
        row.cost_usd = Some(1.29);
        assert_eq!(working, list_sig(&[row.clone()]), "trabalhando, dentro da faixa de 10 centavos não reemite");
        row.cost_usd = Some(1.31);
        assert_ne!(working, list_sig(&[row]));
    }

    #[test]
    fn usage_windows_change_the_signature_and_only_when_present() {
        let mut row: SessionRow = serde_json::from_value(json!({"name": "s"})).unwrap();
        let bare = list_sig(&[row.clone()]);
        row.usage_windows = vec![hangar_api::session::UsageWindow { label: "5h".into(), pct: 42.0, reset_ts: None }];
        let read = list_sig(&[row.clone()]);
        assert_ne!(bare, read);
        row.usage_windows[0].pct = 43.0;
        assert_ne!(read, list_sig(&[row]));
    }

    #[test]
    fn asleep_enters_the_signature_only_when_set() {
        let mut row: SessionRow = serde_json::from_value(json!({"name": "s"})).unwrap();
        let awake = list_sig(&[row.clone()]);
        row.asleep = true;
        let asleep = list_sig(&[row.clone()]);
        assert_ne!(awake, asleep);
        row.wake_surface = Some("terminal".into());
        assert_ne!(asleep, list_sig(&[row]));
    }

    #[test]
    fn a_handoff_and_its_state_change_the_signature() {
        let mut row: SessionRow = serde_json::from_value(json!({"name": "s"})).unwrap();
        let plain = list_sig(&[row.clone()]);
        row.handoff = Some(hangar_api::session::Handoff { provider: "codex".into(), account: "codex:a".into(), ..Default::default() });
        let waiting = list_sig(&[row.clone()]);
        assert_ne!(plain, waiting);
        row.handoff.as_mut().unwrap().state = hangar_api::session::HandoffState::Running;
        assert_ne!(waiting, list_sig(&[row.clone()]));
        assert!(serde_json::to_value(&row).unwrap()["handoff"]["state"] == "running");
        row.handoff = None;
        assert!(serde_json::to_value(&row).unwrap().get("handoff").is_none(), "sem troca, o campo não vai ao JSON");
    }

    #[test]
    fn a_machine_move_phase_changes_the_signature_and_keeps_old_clients_reading() {
        let mut row: SessionRow = serde_json::from_value(json!({"name": "s"})).unwrap();
        row.handoff = Some(hangar_api::session::Handoff { provider: "claude".into(), machine: Some("casa".into()), move_id: Some("m1".into()),
            move_phase: Some("packed".into()), ..Default::default() });
        let packed = list_sig(&[row.clone()]);
        row.handoff.as_mut().unwrap().move_phase = Some("sent".into());
        assert_ne!(packed, list_sig(&[row.clone()]));
        let shown = serde_json::to_value(&row).unwrap()["handoff"].clone();
        assert_eq!(shown["machine"], "casa");
        assert_eq!(shown["move_phase"], "sent");
        assert!(shown.get("not_undone").is_none() && shown.get("uncertain").is_none(), "vazio não vai ao JSON");
        let old: hangar_api::session::Handoff = serde_json::from_value(json!({"state": "waiting", "provider": "codex", "account": "codex:a"})).unwrap();
        assert!(old.machine.is_none(), "a troca de agente continua sem máquina");
    }

    #[test]
    fn the_signature_changes_when_auto_continue_off_changes() {
        let mut row: SessionRow = serde_json::from_value(json!({"name": "s"})).unwrap();
        let on = list_sig(&[row.clone()]);
        row.auto_continue_off = true;
        assert_ne!(on, list_sig(&[row.clone()]));
        assert_eq!(serde_json::to_value(&row).unwrap()["auto_continue_off"], json!(true));
        row.auto_continue_off = false;
        assert_eq!(on, list_sig(&[row.clone()]), "religado, a assinatura volta à de antes");
        assert!(serde_json::to_value(&row).unwrap().get("auto_continue_off").is_none(), "ligado, o campo não vai ao JSON");
    }

    #[test]
    fn the_signature_changes_when_the_description_or_its_suggestion_changes() {
        let mut row: SessionRow = serde_json::from_value(json!({"name": "s"})).unwrap();
        let bare = list_sig(&[row.clone()]);
        row.description = Some("Tela de login".into());
        let described = list_sig(&[row.clone()]);
        assert_ne!(bare, described);
        row.description = Some("Tela de cadastro".into());
        assert_ne!(described, list_sig(&[row.clone()]), "texto novo republica a lista");
        row.description_suggestion = Some("Corrige o login".into());
        assert_ne!(list_sig(&[row.clone()]), list_sig(&[SessionRow { description_suggestion: None, ..row.clone() }]));
        assert_eq!(serde_json::to_value(&row).unwrap()["description"], json!("Tela de cadastro"));
        (row.description, row.description_suggestion) = (None, None);
        assert_eq!(bare, list_sig(&[row.clone()]), "sem descrição, a assinatura volta à de antes");
        let json = serde_json::to_value(&row).unwrap();
        assert!(json.get("description").is_none() && json.get("description_suggestion").is_none(), "sem texto, os campos não vão ao JSON");
    }

    /// A marca de agendamento republica a lista quando muda e só vai ao JSON quando existe.
    #[test]
    fn the_signature_changes_with_the_scheduled_mark() {
        let mut row: SessionRow = serde_json::from_value(json!({"name": "s"})).unwrap();
        let bare = list_sig(&[row.clone()]);
        assert!(serde_json::to_value(&row).unwrap().get("scheduled").is_none());
        row.scheduled = Some(hangar_api::session::ScheduledMark { task: "t1".into(), name: "Revisão".into(), next_run_at: Some("2026-12-07T09:00:00-03:00".into()) });
        let marked = list_sig(&[row.clone()]);
        assert_ne!(bare, marked);
        assert_eq!(serde_json::to_value(&row).unwrap()["scheduled"], json!({"task": "t1", "name": "Revisão", "next_run_at": "2026-12-07T09:00:00-03:00"}));
        row.scheduled.as_mut().unwrap().next_run_at = None;
        assert_ne!(marked, list_sig(&[row.clone()]), "a próxima execução que some republica");
        assert_eq!(serde_json::to_value(&row).unwrap()["scheduled"]["next_run_at"], json!(null));
    }

    /// A resposta com letras que passa a esperar o dono (ou deixa de esperar) republica a lista; sem ela, nada muda.
    #[test]
    fn awaiting_reply_flipping_changes_the_signature() {
        let mut row: SessionRow = serde_json::from_value(json!({"name": "s", "state": "idle"})).unwrap();
        let idle = list_sig(&[row.clone()]);
        assert!(serde_json::to_value(&row).unwrap().get("awaiting_reply").is_none(), "falso não vai ao JSON");
        row.awaiting_reply = true;
        let waiting = list_sig(&[row.clone()]);
        assert_ne!(idle, waiting);
        assert_eq!(serde_json::to_value(&row).unwrap()["awaiting_reply"], json!(true));
        row.awaiting_reply = false;
        assert_eq!(idle, list_sig(&[row]), "de volta, a assinatura é a de antes");
    }

    #[test]
    fn empty_plugin_tool_servers_are_not_serialized() {
        let row: SessionRow = serde_json::from_value(json!({"name": "s"})).unwrap();
        assert!(serde_json::to_value(&row).unwrap().get("plugin_tool_servers").is_none());
        let row: SessionRow = serde_json::from_value(json!({"name": "s", "plugin_tool_servers": ["pmedico"]})).unwrap();
        assert_eq!(serde_json::to_value(&row).unwrap()["plugin_tool_servers"], json!(["pmedico"]));
    }

    /// Valores tirados do `sse._status_sig` do Python.
    /// Formulário novo com a mesma pergunta republica a linha (o card responde pelo ID dele).
    #[test]
    fn form_interaction_id_enters_the_signature() {
        let mut row: SessionRow = serde_json::from_value(json!({"name":"s","question":"Q"})).unwrap();
        let plain = list_sig(&[row.clone()]);
        row.ask_form = Some(json!({"interaction_id":"f1","questions":[]}));
        let first = list_sig(&[row.clone()]);
        assert_ne!(plain, first);
        row.ask_form = Some(json!({"interaction_id":"f2","questions":[]}));
        assert_ne!(first, list_sig(&[row]));
    }

    #[test]
    fn status_sig_matches_python() {
        let cases = [
            ("", json!(null)),
            ("🤖 Opus 4.5 │ 💬 1k/2k 50k/200k", json!(["Opus 4.5", 5, null, null, null])),
            ("🤖 Sonnet 4.5 (high✦) │ 💬 3k/4k 40k/200k │ ⚡5h 12% │ 📅7d 3 %", json!(["Sonnet 4.5", 4, "12", "3", "high✦"])),
            ("π kimi │ 💬 ctx 10k/1M", json!([null, 0, null, null, null])),
            ("🤖 X │ 💬 25k/1k 5k/200k", json!(["X", 0, null, null, null])),
            ("🤖 X │ 💬 1.2.3/4k 1,5k/1,000", json!(["X", 300, null, null, null])),
            ("💬 7/8", json!([null, null, null, null, null])),
            ("🤖  (low) │ 💬 1k/2k 0/0", json!(["", null, null, null, "low"])),
            ("🤖 X │ 💬 1k/1k 12.5k/100k", json!(["X", 2, null, null, null])),
        ];
        for (line, want) in cases {
            assert_eq!(status_sig(Some(line)), want, "{line}");
        }
        assert_eq!(status_sig(None), Value::Null);
    }

    /// Cauda da assinatura do `sse._list_sig` para uma linha com grupo, byte a byte.
    #[test]
    fn group_fields_match_python() {
        let row: SessionRow = serde_json::from_value(json!({"name": "s", "pair_peers": ["a", "é"], "pair_gid": "g",
            "pair_task": "T", "pair_external": {"alias": "x", "owner": "o", "session": "s"}})).unwrap();
        assert!(list_sig([&row]).ends_with(r#"["a", "é"], "g", "T", {"alias": "x", "owner": "o", "session": "s"}]]"#));
    }

    /// Servidor que sobe ou cai na sessão republica a linha; sem portas, a cauda do Python fica igual.
    #[test]
    fn only_the_ports_changing_changes_the_sig() {
        let mut row: SessionRow = serde_json::from_value(json!({"name": "s", "pair_peers": ["a"], "pair_gid": "g", "pair_task": "T"})).unwrap();
        let none = list_sig([&row]);
        assert!(none.ends_with(r#"["a"], "g", "T", null]]"#));
        row.ports = vec![hangar_api::session::PortEntry { port: 8123, process: "python3".into(), pid: 7, shared: false }];
        let one = list_sig([&row]);
        assert_ne!(none, one);
        row.ports[0].port = 8124;
        assert_ne!(one, list_sig([&row]));
    }

    /// Trocar só a etiqueta do grupo republica a lista; sem etiqueta, a cauda do Python fica igual.
    #[test]
    fn pair_tag_changes_the_sig() {
        let mut row: SessionRow = serde_json::from_value(json!({"name": "s", "pair_peers": ["a"], "pair_gid": "g", "pair_task": "T"})).unwrap();
        let none = list_sig([&row]);
        assert!(none.ends_with(r#"["a"], "g", "T", null]]"#));
        row.pair_tag = Some(hangar_api::session::PairTag { label: Some("x".into()), color: None });
        let one = list_sig([&row]);
        assert_ne!(none, one);
        row.pair_tag = Some(hangar_api::session::PairTag { label: Some("x".into()), color: Some("blue".into()) });
        assert_ne!(one, list_sig([&row]));
    }

    /// A ferramenta em uso entra na assinatura só quando existe; ausente, a cauda do Python fica igual.
    #[test]
    fn current_tool_changes_the_sig_only_when_present() {
        use hangar_api::session::{CurrentTool, ToolFamily};
        let mut row: SessionRow = serde_json::from_value(json!({"name": "s", "state": "working", "pair_peers": ["a"], "pair_gid": "g", "pair_task": "T"})).unwrap();
        let none = list_sig([&row]);
        assert!(none.ends_with(r#"["a"], "g", "T", null]]"#));
        row.current_tool = Some(CurrentTool { family: ToolFamily::Read, name: "Read".into(), target: Some("a.rs".into()) });
        let one = list_sig([&row]);
        assert_ne!(none, one);
        row.current_tool.as_mut().unwrap().target = Some("b.rs".into());
        assert_ne!(one, list_sig([&row]));
    }

    /// O "Liberar" só muda o nível do par: a lista tem de sair de novo.
    #[test]
    fn outside_pair_level_changes_the_sig() {
        let row = |level: &str, pending: bool| -> SessionRow { serde_json::from_value(json!({"name": "s", "pair_externals": [
            {"alias": "x", "owner": "o", "session": "s", "address": "https://x.ts.net:8443", "level": level, "pending": pending}]})).unwrap() };
        let view = list_sig([&row("view", true)]);
        assert_ne!(view, list_sig([&row("full", true)]));
        assert_ne!(view, list_sig([&row("view", false)]));
    }

    #[test]
    fn a_new_compact_point_emits_the_list() {
        let row = |at: Option<u64>| -> SessionRow {
            serde_json::from_value(json!({"name": "s", "context": {"used": 10, "window": 1_000_000, "compact_at": at}})).unwrap() };
        assert_ne!(list_sig([&row(None)]), list_sig([&row(Some(517_000))]));
        assert_ne!(list_sig([&row(Some(367_000))]), list_sig([&row(Some(517_000))]));
        let auto: SessionRow = serde_json::from_value(json!({"name": "s", "context": {"used": 10, "window": 1_000_000, "compact_auto": true}})).unwrap();
        assert_ne!(list_sig([&row(None)]), list_sig([&auto]));
    }

    #[test]
    fn context_sig_buckets() {
        assert_eq!(context_sig(None), None);
        assert_eq!(context_sig(Some(&ContextUse { used: 5, window: 0, compact_at: None, compact_auto: false })), None);
        assert_eq!(context_sig(Some(&ContextUse { used: 149_999, window: 200_000, compact_at: None, compact_auto: false })), Some(14));
        assert_eq!(context_sig(Some(&ContextUse { used: 10, window: 1_000_000, compact_at: None, compact_auto: false })), Some(0));
    }
}
