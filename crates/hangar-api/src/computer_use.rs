//! Etapas do Computer Use: o MCP escreve frases para o próprio registro ("mouse 'botão Voltar' click (63,758)"), e
//! daqui elas saem como ação e alvo para os apps desenharem na língua da pessoa.
use serde::{Deserialize, Serialize};

const TARGET_CHARS: usize = 200;
/// Motivos do `act` que responde "parou" só porque não havia o que fazer: a chamada cumpriu o pedido.
const FULFILLED: [&str; 3] = ["decidido, sem agir", "objetivo confirmado", "leitura da tela, sem ações"];
const CLOSE_FAILED: &str = "; falha ao fechar sessão";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerAction {
    Click, DoubleClick, Hover, Drag, Scroll, Type, Keys, Open, Close, Window, Select, Toggle, Check, Uncheck,
    /// Ação que um servidor mais novo conhece e este app ainda não.
    #[serde(other)]
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerPhase {
    Connecting, Reading, Deciding, Capturing, Asking,
    #[serde(other)]
    Working,
}

/// Uma linha do `tool-progress`. Sem `phase` nem `action`, a etapa é de outro MCP e não entra no desenho.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ComputerStep {
    pub t: Option<f64>,
    /// Há quantos segundos a etapa começou, pelo relógio do servidor: o do aparelho pode estar adiantado.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<ComputerPhase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<ComputerAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

pub fn phase(message: &str) -> Option<ComputerPhase> {
    Some(match message {
        "conectando ao computador" | "reconectando ao computador" => ComputerPhase::Connecting,
        "lendo a tela" => ComputerPhase::Reading,
        "decidindo o próximo passo" => ComputerPhase::Deciding,
        "capturando a tela" => ComputerPhase::Capturing,
        "pedindo ajuda visual" => ComputerPhase::Asking,
        _ => return None,
    })
}

pub fn action(message: &str) -> Option<(ComputerAction, Option<String>)> {
    use ComputerAction::*;
    let (kind, rest) = message.split_once(' ').unwrap_or((message, ""));
    let mut named = rest;
    let action = match kind {
        "mouse" => {
            let (before, _) = rest.rsplit_once(" (")?;
            let (name, mode) = before.rsplit_once(' ').unwrap_or(("", before));
            named = name;
            match mode { "click" => Click, "double" => DoubleClick, "move" => Hover, "drag" => Drag, "scroll" => Scroll, _ => return None }
        }
        "invoke" => Click,
        "set_value" | "text" => Type,
        "keys" => {
            // O rótulo da tecla é explicação; o que a pessoa reconhece é a combinação.
            let keys = rest.rsplit_once("' ").map_or(rest, |(_, keys)| keys).trim();
            return Some((Keys, clip(keys)));
        }
        "launch" => {
            let label = rest.strip_prefix('\'').and_then(|r| r.split_once("' ")).map(|(label, _)| label);
            // Caminho do Windows tem espaço; o `.exe` diz onde o programa acaba.
            let path = rest.to_ascii_lowercase().find(".exe").map_or_else(|| rest.split_whitespace().next(), |end| rest.get(..end + 4));
            let program = || path.and_then(|p| p.rsplit(['/', '\\']).next());
            return Some((Open, label.or_else(program).and_then(clip)));
        }
        "expand" => Open,
        "collapse" => Close,
        "activate" => Window,
        "select" | "focus" => Select,
        "scroll" => Scroll,
        "toggle" => Toggle,
        "check" => Check,
        "uncheck" => Uncheck,
        _ => return None,
    };
    Some((action, quoted(named).and_then(clip)))
}

/// O nome entre aspas simples. Vai até a última aspa, porque o próprio nome pode ter apóstrofo.
fn quoted(text: &str) -> Option<&str> {
    let text = text.split(" [linha: ").next().unwrap_or(text);
    let start = text.find('\'')? + 1;
    let end = text.rfind('\'')?;
    text.get(start..end)
}

fn clip(text: &str) -> Option<String> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then(|| text.chars().take(TARGET_CHARS).collect())
}

/// Chamada que grava etapas do Computer Use. O MCP só grava quando o id é do Claude (`toolu_`).
pub fn is_computer_run(tool_name: Option<&str>, tool_use_id: Option<&str>) -> bool {
    tool_use_id.is_some_and(|id| id.starts_with("toolu_"))
        && tool_name.is_some_and(|name| name.starts_with("mcp__")
            && ["objetivo", "act"].iter().any(|tool| name.ends_with(&format!("hangar-computer-control__{tool}"))))
}

/// As etapas feitas e a de agora. Rodando, a última linha é o que acontece neste momento e ainda não conta como feita.
pub fn split_steps(steps: &[ComputerStep], running: bool) -> (Vec<&ComputerStep>, Option<&ComputerStep>) {
    let now = steps.last().filter(|_| running);
    let done = &steps[..steps.len() - usize::from(now.is_some())];
    (done.iter().filter(|s| s.action.is_some()).collect(), now)
}

/// Por que o Computer Use parou antes do fim: `None` quando terminou o pedido, texto vazio quando não disse o motivo.
pub fn stop_reason(result: &str, is_error: bool) -> Option<String> {
    let first_line = |text: &str| text.trim().lines().next().unwrap_or_default().trim().to_owned();
    if is_error { return Some(first_line(result)); }
    // Chamada feita dentro de um script chega embrulhada em `{"result": "…"}`.
    let wrapped = serde_json::from_str::<serde_json::Value>(result).ok();
    let text = match wrapped.as_ref().and_then(|v| v.get("result")) { Some(inner) => inner.as_str()?, None => result };
    if let Some(reason) = text.strip_prefix("parou:") { return Some(first_line(reason)); }
    let act = serde_json::from_str::<serde_json::Value>(text).ok()?;
    if act.get("decisao")?.as_str()? == "agiu" { return None; }
    let reason = act.get("motivo").and_then(|m| m.as_str()).unwrap_or_default();
    // O erro ao fechar entra no fim do mesmo motivo e desfaz o sucesso.
    if !FULFILLED.iter().any(|done| reason.starts_with(done)) { return Some(first_line(reason)); }
    reason.rfind(CLOSE_FAILED).map(|at| first_line(&reason[at + "; ".len()..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(message: &str) -> (ComputerAction, String) {
        let (action, target) = action(message).unwrap();
        (action, target.unwrap_or_default())
    }

    #[test]
    fn actions_become_verb_and_target() {
        use ComputerAction::*;
        for (message, expected) in [
            ("mouse 'botão Voltar' click (63,758)", (Click, "botão Voltar")),
            ("mouse 'ícone de saúde do Hangar (dois anéis, topo)' click (47,125)", (Click, "ícone de saúde do Hangar (dois anéis, topo)")),
            ("mouse click (10,20)", (Click, "")),
            ("mouse 'arquivo' double (1,2)", (DoubleClick, "arquivo")),
            ("invoke button 'Salvar' [linha: Cliente 'A']", (Click, "Salvar")),
            ("invoke button 'Fechar' (title bar button: closes the whole application window)", (Click, "Fechar")),
            ("invoke button 'Pasta d'água'", (Click, "Pasta d'água")),
            ("set_value edit 'Nome' = ***", (Type, "Nome")),
            ("text *** em edit 'Nome'", (Type, "Nome")),
            ("text *** no foco atual", (Type, "")),
            ("keys 'atalho ir para conversa' CTRL+K", (Keys, "CTRL+K")),
            ("keys Escape", (Keys, "Escape")),
            ("launch 'Google Chrome' /usr/bin/google-chrome-stable", (Open, "Google Chrome")),
            ("launch C:\\Program Files\\PMEDICO.EXE /x", (Open, "PMEDICO.EXE")),
            ("launch /usr/bin/kitty --hold", (Open, "kitty")),
            ("activate window 'Hangar'", (Window, "Hangar")),
            ("scroll pane 'Lista' down", (Scroll, "Lista")),
        ] {
            assert_eq!(read(message), (expected.0, expected.1.to_owned()), "{message}");
        }
        assert_eq!(action("abrindo a página"), None);
    }

    #[test]
    fn only_claude_calls_of_the_computer_tools_have_steps() {
        assert!(is_computer_run(Some("mcp__hangar-computer-control__objetivo"), Some("toolu_1")));
        assert!(is_computer_run(Some("mcp__plugin_hangar-computer-control__act"), Some("toolu_1")));
        assert!(!is_computer_run(Some("mcp__hangar-computer-control__estado"), Some("toolu_1")));
        assert!(!is_computer_run(Some("mcp__hangar-computer-control__objetivo"), Some("repl_1")));
    }

    #[test]
    fn the_last_line_is_the_present_only_while_running() {
        let click = ComputerStep { action: Some(ComputerAction::Click), ..Default::default() };
        let reading = ComputerStep { phase: Some(ComputerPhase::Reading), ..Default::default() };
        let steps = [reading.clone(), click.clone(), click.clone()];
        assert_eq!(split_steps(&steps, true), (vec![&click], Some(&click)));
        assert_eq!(split_steps(&steps, false), (vec![&click, &click], None));
        assert_eq!(split_steps(&[], true), (vec![], None));
    }

    #[test]
    fn stop_reason_reads_every_shape_of_answer() {
        assert_eq!(stop_reason("concluído: ok\n1. x", false), None);
        assert_eq!(stop_reason("parou: a janela fechou\n1. x", false).as_deref(), Some("a janela fechou"));
        assert_eq!(stop_reason(r#"{"result":"parou: tempo esgotado"}"#, false).as_deref(), Some("tempo esgotado"));
        assert_eq!(stop_reason(r#"{"decisao":"agiu","motivo":null}"#, false), None);
        assert_eq!(stop_reason(r#"{"decisao":"parou","motivo":"decidido, sem agir"}"#, false), None);
        assert_eq!(stop_reason(r#"{"decisao":"parou","motivo":"objetivo confirmado (97%) na janela 'X'"}"#, false), None);
        assert_eq!(stop_reason(r#"{"result":"{\"decisao\":\"parou\",\"motivo\":\"sem ação\"}"}"#, false).as_deref(), Some("sem ação"));
        assert_eq!(stop_reason(r#"{"decisao":"parou","motivo":"objetivo confirmado (95%). Leitura: a\nb; falha ao fechar sessão: x"}"#, false).as_deref(),
            Some("falha ao fechar sessão: x"));
        assert_eq!(stop_reason("cancelado\npelo usuário", true).as_deref(), Some("cancelado"));
    }

    #[test]
    fn a_newer_server_does_not_break_the_app() {
        let step: ComputerStep = serde_json::from_str(r#"{"t":1,"message":"x","action":"pinch"}"#).unwrap();
        assert_eq!(step.action, Some(ComputerAction::Other));
    }
}
