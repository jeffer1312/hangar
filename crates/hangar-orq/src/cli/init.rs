//! `orq init`: o `orq.json` da execução, gravado pelo árbitro no lançamento.
use std::fs;
use std::io;

use serde_json::{Map, Value, json};

use hangar_core::pycompat::{py, pyjson};

use super::args::Parsed;
use super::{Failure, Report, event, follow, project, read, run};

/// `orq init --auto` sem `--jev`: "on" só depois de medidas as perguntas sem descarte errado.
const AUTO_JEV_DEFAULT: &str = "on";

pub(crate) fn init(dir: Option<&str>, parsed: &Parsed) -> Result<Report, Failure> {
    parsed.require(&["arbiter", "repo", "contract"])?;
    let jev = parsed.value_choice("jev", &["on", "shadow"])?;
    let regex = parsed.value_choice("regex", &["on", "shadow"])?;
    let arbiter = parsed.required("arbiter")?;
    let d = run::base_dir(dir)?;
    let contract = run::resolve(&run::expand_user(parsed.required("contract")?));
    match fs::read(&contract).and_then(|raw| String::from_utf8(raw).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))) {
        Ok(text) => {
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            if let Some(too_big) = read::over_cap(&read::contract_parts(&text).0) {
                return Err(Failure::Orq(too_big));
            }
        }
        // Escrito depois do init: o `orq read contract` cobra o teto então.
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(Failure::Orq(format!("contract unreadable: {}: {error}", contract.display()))),
    }
    let repo = run::resolve(&run::expand_user(parsed.required("repo")?));
    let mut config = Map::new();
    config.insert("arbiter".into(), json!(arbiter));
    config.insert("repo".into(), json!(repo.to_string_lossy()));
    config.insert("contract".into(), json!(contract.to_string_lossy()));
    config.insert("untouchables".into(), json!(parsed.all("untouchable")));
    let old = match crate::runs::optional_json(&d.join("orq.json")) {
        Ok(Some(Value::Object(old))) => Some(old),
        _ => None,
    };
    let previous = |key: &str| old.as_ref().and_then(|o| o.get(key)).filter(|v| crate::truthy(v)).cloned();
    // Reinício que esquece o --auto não pode tornar a execução comum: o orquestrador pararia.
    let auto = parsed.flag("auto") || old.as_ref().and_then(|o| o.get("auto")) == Some(&Value::Bool(true));
    if auto {
        if parsed.value("plan").is_none_or(str::is_empty) {
            return Err(Failure::Orq("--auto needs --plan: the orchestrator reads the Tasks from it".into()));
        }
        config.insert("auto".into(), json!(true));
        config.insert("jev".into(), jev.map(|v| json!(v)).or_else(|| previous("jev")).unwrap_or_else(|| json!(AUTO_JEV_DEFAULT)));
        config.insert("regex".into(), regex.map(|v| json!(v)).or_else(|| previous("regex")).unwrap_or_else(|| json!("shadow")));
    } else if jev.is_some() || regex.is_some() {
        return Err(Failure::Orq("--jev and --regex only apply with --auto".into()));
    }
    match parsed.value("plan").filter(|p| !p.is_empty()) {
        Some(plan) => {
            let plan = run::resolve(&run::expand_user(plan));
            let shown = plan.to_string_lossy().into_owned();
            let text = project::plan_text(&shown)?;
            let Some(stamp) = project::PREPARADO.captures(&text) else {
                return Err(Failure::Orq(
                    "plan not prepared: run the preparar-plano agent, which ends with `orq plan-check <plan> --repo <repo> --stamp`".into(),
                ));
            };
            if stamp[1] != crate::plan::sha(&text) {
                return Err(Failure::Orq(
                    "plan changed after preparation: run `orq plan-check <plan> --repo <repo> --stamp` again".into(),
                ));
            }
            config.insert("plan".into(), json!(shown));
        }
        // Só a execução de antes dos planos carimbados reinicia sem plano, e continua sem.
        None if old.as_ref().is_none_or(|o| o.contains_key("plan")) => {
            return Err(Failure::Orq(
                "plan required: pass --plan <stamped orchestration plan>; only a run started without a plan re-inits without one".into(),
            ));
        }
        None => {}
    }
    let same_arbiter = old.as_ref().and_then(|o| o.get("arbiter")) == Some(&json!(arbiter));
    if let Some(identity) = previous("arbiter_identity").filter(|_| same_arbiter) {
        // Reconfigurar a execução não associa uma sessão recriada com o mesmo nome.
        config.insert("arbiter_identity".into(), identity);
    } else if same_arbiter {
        run::journal_append(&d, &format!("session identity unavailable: {arbiter}: previous init has no recorded identity"))?;
    } else if let Some(identity) = event::capture_identities(&d, &[arbiter])?.remove(arbiter).filter(|i| crate::truthy(i)) {
        config.insert("arbiter_identity".into(), identity);
    }
    let config = Value::Object(config);
    fs::write(d.join("orq.json"), pyjson::dumps_indent(&config, 2, false))?;
    run::snapshot_plan(&d, config.get("plan").and_then(Value::as_str));
    let mut entry = format!("orq init: arbiter={arbiter} repo={}", py::py_str(&config["repo"]));
    if auto {
        entry.push_str(&format!(" auto jev={} regex={}", py::py_str(&config["jev"]), py::py_str(&config["regex"])));
    }
    run::journal_append(&d, &entry)?;
    if auto {
        follow::record_session(&d, arbiter, Some("arbitro"), &Value::Null);
    }
    Ok(Report::line("ok"))
}
