//! Modelo e esforço em uso numa sessão Claude com terminal, numa ordem só para todos os leitores (lista,
//! reabertura, cura). Esforço: a statusline desta vida, a última saída do `/effort` ou do `/model` desta
//! vida no transcript (voltar ao padrão encerra ali, sem esforço), o `CLAUDE_CODE_EFFORT_LEVEL` do processo,
//! o `--effort` dele ou o da abertura.
//! Modelo: o da statusline desta vida; sem ela, quem chama fica com o que já tinha (o transcript não traz o
//! `[1m]` da escolha).
use std::path::{Path, PathBuf};

use hangar_transcript::effort::Scan;

use super::facts_files::{self, Published};
use super::procs::ProcessView;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionChoices {
    /// A linha inteira da statusline, quando ela é desta vida.
    pub line: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// A escolha desta vida foi voltar ao padrão (`/effort auto`): sem esforço, e a reabertura não repõe o da abertura.
    pub effort_default: bool,
}

#[derive(Default)]
pub struct Inputs<'a> {
    pub conversation: Option<&'a str>,
    pub config_dirs: &'a [PathBuf],
    /// Época em s.
    pub now: f64,
    /// Começo desta vida da sessão: statusline ou escolha no transcript mais velhas são de outra vida.
    pub life_start: Option<f64>,
    pub transcript: Option<&'a Path>,
    pub agent_pid: Option<i64>,
    pub opened_effort: Option<&'a str>,
}

/// A statusline publicada, só quando é desta vida.
pub fn sidecar(inputs: &Inputs<'_>) -> Option<Published> {
    facts_files::published_status_where(inputs.conversation, inputs.config_dirs, inputs.now, |published| {
        inputs.life_start.is_none_or(|start| published.ts.is_some_and(|ts| ts >= start && ts <= inputs.now + 5.0))
    })
}

/// Lê o transcript inteiro: para a reabertura e a cura, que são raras. A lista usa `session_effort`.
pub fn session_choices(inputs: &Inputs<'_>) -> SessionChoices {
    let transcript = || {
        let scan = Scan::default().advance(inputs.transcript?, &mut Vec::new()).ok()?;
        scan.choice_since(inputs.life_start).map(|choice| choice.map(str::to_owned))
    };
    let process = || inputs.agent_pid.and_then(|pid| process_effort(&super::procs::SystemProcs::default(), pid).ok().flatten());
    pick(sidecar(inputs), transcript, process, inputs.opened_effort)
}

/// A ordem das fontes, com as caras só lidas quando as de antes não responderam.
/// `transcript` dá `Some(None)` quando a escolha desta vida foi voltar ao padrão.
pub fn pick(published: Option<Published>, transcript: impl FnOnce() -> Option<Option<String>>,
            process: impl FnOnce() -> Option<String>, opened: Option<&str>) -> SessionChoices {
    let mut choices = published
        .map(|p| SessionChoices { line: Some(p.line), model: p.model, effort: p.effort, effort_default: false })
        .unwrap_or_default();
    if choices.effort.is_some() { return choices; }
    // O `/effort auto` desta vida desfaz o `--effort` do processo e o da abertura.
    if let Some(choice) = transcript() {
        choices.effort_default = choice.is_none();
        choices.effort = choice;
        return choices;
    }
    choices.effort = process();
    if choices.effort.is_none() { choices.effort = opened.filter(|effort| !effort.is_empty()).map(str::to_owned); }
    choices
}

/// O `CLAUDE_CODE_EFFORT_LEVEL` do agente e, sem ele, o `--effort` da linha de comando dele. `Err`: o
/// processo não foi lido, o que não diz que ele está sem esforço.
pub fn process_effort(procs: &dyn ProcessView, pid: i64) -> std::io::Result<Option<String>> {
    let env = procs.env_var(pid, "CLAUDE_CODE_EFFORT_LEVEL")?
        .map(|value| value.to_string_lossy().trim().to_ascii_lowercase()).filter(|value| !value.is_empty());
    if env.is_some() { return Ok(env); }
    Ok(argv_effort(&procs.argv_checked(pid)?))
}

fn argv_effort(argv: &[String]) -> Option<String> {
    let mut args = argv.iter();
    while let Some(arg) = args.next() {
        if let Some(value) = arg.strip_prefix("--effort=") { return Some(value.to_owned()).filter(|v| !v.is_empty()); }
        if arg == "--effort" { return args.next().filter(|v| !v.is_empty()).cloned(); }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn the_effort_follows_the_order_of_the_sources() {
        let tmp = tempfile::tempdir().unwrap();
        let dirs = [tmp.path().to_owned()];
        let transcript = tmp.path().join("c.jsonl");
        write(&transcript, &format!("{}\n", serde_json::json!({"type": "user", "timestamp": "1970-01-01T00:15:00Z",
            "message": {"content": "<local-command-stdout>Set effort level to xhigh</local-command-stdout>"}})));
        let inputs = |life_start| Inputs { conversation: Some("c"), config_dirs: &dirs, now: 1000.0, life_start,
            transcript: Some(&transcript), opened_effort: Some("low"), ..Default::default() };
        assert_eq!(session_choices(&inputs(Some(800.0))).effort.as_deref(), Some("xhigh"), "sem statusline, o transcript desta vida");
        assert_eq!(session_choices(&inputs(Some(950.0))).effort.as_deref(), Some("low"), "escolha de outra vida não vale");
        write(&tmp.path().join(".hangar-status/c.json"), r#"{"line": "L", "model": "opus[1m]", "effort": "max", "ts": 900}"#);
        let choices = session_choices(&inputs(Some(800.0)));
        assert_eq!((choices.model.as_deref(), choices.effort.as_deref(), choices.line.as_deref()), (Some("opus[1m]"), Some("max"), Some("L")));
        let old_life = session_choices(&inputs(Some(950.0)));
        assert_eq!((old_life.model, old_life.effort.as_deref(), old_life.line), (None, Some("low"), None), "statusline de outra vida não vale");
    }

    #[test]
    fn going_back_to_the_default_ends_the_order() {
        let fail = || -> Option<String> { panic!("depois de voltar ao padrão, o processo não é lido") };
        let reset = pick(None, || Some(None), fail, Some("low"));
        assert_eq!((reset.effort, reset.effort_default), (None, true));
        assert_eq!(pick(None, || None, || Some("high".into()), Some("low")).effort.as_deref(), Some("high"));
    }

    #[test]
    fn the_effort_of_the_command_line() {
        let argv = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(argv_effort(&argv(&["claude", "--effort", "high"])).as_deref(), Some("high"));
        assert_eq!(argv_effort(&argv(&["claude", "--effort=max"])).as_deref(), Some("max"));
        assert_eq!(argv_effort(&argv(&["claude", "--model", "opus"])), None);
    }
}
