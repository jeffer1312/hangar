//! O registro de uma ação direta do Assistente na conversa, montado da chamada (`RoundCall`) e do que ela devolveu.
use hangar_api::assistant::{DoneAction, DoneKind, IntegrationLogo, RoundCall};
use serde_json::Value;

/// O texto que vai junto (recado, mensagem) e o motivo da falha: o bastante para duas linhas de citação.
const TEXT_MAX: usize = 300;

/// A ação que `call` fez, para o cartão da conversa. `result` é o que a tool devolveu (o nome final da sessão, a próxima
/// vez da tarefa); `failed`, o motivo quando não deu. `None` para a chamada que não é ação direta.
#[must_use]
pub fn done_action(call: &RoundCall, result: Option<&Value>, failed: Option<&str>) -> Option<DoneAction> {
    let args = &call.arguments;
    let got = |key: &str| result.and_then(|r| text(r, key).or_else(|| r.get("task").and_then(|t| text(t, key))));
    let mut done = DoneAction { failed: failed.map(reason), ..DoneAction::default() };
    match call.tool.as_str() {
        "send" => {
            done.kind = DoneKind::Send;
            done.target = text(args, "alvo");
            done.session.clone_from(&done.target);
            done.text = text(args, "texto").map(cut);
        }
        "new_session" => {
            done.kind = DoneKind::NewSession;
            done.target = text(args, "nome");
            done.session = match (text(args, "machine"), &done.target) {
                (Some(machine), Some(name)) if !name.contains("::") => Some(format!("{machine}::{name}")),
                (_, name) => name.clone(),
            };
            done.machine = text(args, "machine");
            done.cwd = text(args, "cwd");
            done.provider = text(args, "provider");
            done.effort = text(args, "effort");
        }
        "close_session" => {
            done.kind = DoneKind::CloseSession;
            done.target = text(args, "alvo");
        }
        "session_rename" => {
            done.kind = DoneKind::RenameSession;
            done.target = text(args, "new_name");
            done.from = text(args, "alvo");
            // O nome novo na mesma máquina do antigo: o "Abrir sessão" vai à sessão renomeada.
            done.session = done.target.as_ref().map(|name| match done.from.as_deref().and_then(|from| from.rsplit_once("::")) {
                Some((server, _)) => format!("{server}::{name}"),
                None => name.clone(),
            });
        }
        "session_description" => {
            done.kind = DoneKind::DescribeSession;
            done.target = text(args, "alvo");
            done.session.clone_from(&done.target);
            done.text = text(args, "texto").map(cut);
        }
        "scheduled_tasks" => {
            done.kind = match text(args, "action").as_deref() {
                Some("create") => DoneKind::TaskCreate,
                Some("delete") => DoneKind::TaskDelete,
                _ => DoneKind::TaskChange,
            };
            done.target = args.get("task").and_then(|task| text(task, "name")).or_else(|| got("name")).or_else(|| text(args, "id"));
            done.when = got("next_run_at").filter(|_| done.kind != DoneKind::TaskDelete);
        }
        "assistant_memory_save" => {
            done.kind = DoneKind::Memory;
            done.target = text(args, "title");
        }
        "integration_send" => {
            let tool = text(args, "tool").unwrap_or_default();
            let inner = args.get("arguments").unwrap_or(&Value::Null);
            done.app = text(args, "app");
            done.integration = text(args, "integration");
            done.logo = done.integration.as_deref().and_then(IntegrationLogo::from_integration_id);
            if is_message(&tool) {
                done.kind = DoneKind::Message;
                done.target = recipient(inner);
                done.text = ["text", "message", "body", "content"].iter().find_map(|key| text(inner, key)).map(cut);
            } else {
                done.kind = DoneKind::Integration;
                done.target = Some(humanize(&tool));
            }
            done.tool = Some(tool);
        }
        _ => return None,
    }
    Some(done)
}

/// A linha da conversa que vai junto do registro: o cliente antigo a mostra, e a rodada seguinte a lê para não repetir.
#[must_use]
pub fn done_text(done: &DoneAction) -> String {
    let target = done.target.as_deref().unwrap_or("?");
    let app = done.app.as_deref().unwrap_or("integração");
    let (ok, fail) = match done.kind {
        DoneKind::Send => (format!("Recado enviado para {target}"), format!("Não consegui mandar o recado para {target}")),
        DoneKind::NewSession => (format!("Sessão aberta: {target}"), format!("Não consegui abrir a sessão {target}")),
        DoneKind::CloseSession => (format!("Sessão fechada: {target}"), format!("Não consegui fechar a sessão {target}")),
        DoneKind::RenameSession => (format!("Sessão renomeada para {target}"), format!("Não consegui renomear a sessão para {target}")),
        DoneKind::DescribeSession => (format!("Descrição atualizada: {target}"), format!("Não consegui atualizar a descrição de {target}")),
        DoneKind::TaskCreate => (format!("Tarefa agendada: {target}"), format!("Não consegui agendar a tarefa {target}")),
        DoneKind::TaskDelete => (format!("Tarefa agendada apagada: {target}"), format!("Não consegui apagar a tarefa {target}")),
        DoneKind::TaskChange => (format!("Tarefa agendada alterada: {target}"), format!("Não consegui alterar a tarefa {target}")),
        DoneKind::Memory => (format!("Guardado na Memória: {target}"), format!("Não consegui guardar na Memória: {target}")),
        DoneKind::Message => match done.target.as_deref() {
            Some(to) => (format!("Mensagem enviada no {app} para {to}"), format!("Não consegui mandar a mensagem no {app} para {to}")),
            None => (format!("Mensagem enviada no {app}"), format!("Não consegui mandar a mensagem no {app}")),
        },
        DoneKind::Integration | DoneKind::Other => (format!("Feito no {app}: {target}"), format!("Não consegui fazer no {app}: {target}")),
    };
    let mut out = match &done.failed {
        Some(why) => format!("{fail}: {why}"),
        None => ok,
    };
    if let Some(text) = &done.text {
        out.push_str(&format!(" — \"{text}\""));
    }
    out
}

/// O motivo como o dono lê: sem o código técnico que a tool põe na frente (`assistant_invalid: ...`).
fn reason(raw: &str) -> String {
    let raw = raw.trim();
    let body = match raw.split_once(": ") {
        Some((code, rest)) if !code.is_empty() && code.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') => rest,
        _ => raw,
    };
    cut(body.trim().to_owned())
}

fn cut(text: String) -> String {
    if text.chars().count() <= TEXT_MAX { return text; }
    let mut out: String = text.chars().take(TEXT_MAX).collect();
    out.push('…');
    out
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key)?.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

/// Ferramenta que manda mensagem a alguém (Slack, e-mail): o cartão diz para quem e cita o texto.
fn is_message(tool: &str) -> bool {
    let tool = tool.to_ascii_lowercase();
    ["send", "post", "reply", "message"].iter().any(|word| tool.contains(word))
}

/// Para quem foi, quando os argumentos dizem de um jeito que a pessoa lê. O id do Slack (`C0123ABCD`, `D…`) não diz.
fn recipient(args: &Value) -> Option<String> {
    let opaque = |s: &str| s.len() >= 8 && s.starts_with(['C', 'D', 'G', 'U', 'W']) && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    ["to", "recipient", "email", "channel_name", "user_name", "channel"].iter().find_map(|key| {
        let value = args.get(*key)?;
        let value = value.as_str().map(str::to_owned).or_else(|| value.as_array()?.iter().filter_map(Value::as_str).next().map(str::to_owned))?;
        let value = value.trim().to_owned();
        (!value.is_empty() && !opaque(&value)).then_some(value)
    })
}

/// `snake_case` ou `kebab-case` como frase: "create_event" vira "Create event".
fn humanize(name: &str) -> String {
    let spaced = name.replace(['_', '-'], " ");
    let mut chars = spaced.trim().chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(tool: &str, arguments: Value) -> RoundCall {
        RoundCall { tool: tool.into(), arguments, failed: false, unread: false, file: None }
    }

    #[test]
    fn each_hangar_action_becomes_its_card() {
        let send = done_action(&call("send", json!({"alvo": "revisar-pr-1055", "texto": "Pode revisar?"})), None, None).unwrap();
        assert_eq!((send.kind, send.target.as_deref(), send.text.as_deref(), send.session.as_deref()),
            (DoneKind::Send, Some("revisar-pr-1055"), Some("Pode revisar?"), Some("revisar-pr-1055")));
        let opened = done_action(&call("new_session", json!({"nome": "limpar-gmail", "cwd": "/home/j", "machine": "note", "provider": "claude",
            "effort": "high"})), None, None).unwrap();
        assert_eq!((opened.kind, opened.session.as_deref(), opened.cwd.as_deref(), opened.effort.as_deref()),
            (DoneKind::NewSession, Some("note::limpar-gmail"), Some("/home/j"), Some("high")));
        let renamed = done_action(&call("session_rename", json!({"new_name": "novo", "alvo": "casa::velho"})), None, None).unwrap();
        assert_eq!((renamed.target.as_deref(), renamed.from.as_deref(), renamed.session.as_deref()), (Some("novo"), Some("casa::velho"), Some("casa::novo")));
        let task = done_action(&call("scheduled_tasks", json!({"action": "create", "task": {"name": "Resumo do Slack"}})),
            Some(&json!({"task": {"next_run_at": "2026-12-18T11:00:00Z"}})), None).unwrap();
        assert_eq!((task.kind, task.target.as_deref(), task.when.as_deref()), (DoneKind::TaskCreate, Some("Resumo do Slack"), Some("2026-12-18T11:00:00Z")));
        let memory = done_action(&call("assistant_memory_save", json!({"title": "Prefiro respostas curtas"})), None, None).unwrap();
        assert_eq!((memory.kind, memory.target.as_deref()), (DoneKind::Memory, Some("Prefiro respostas curtas")));
        assert!(done_action(&call("sessions", json!({})), None, None).is_none(), "leitura não vira registro");
    }

    #[test]
    fn an_integration_send_names_who_got_it_only_when_readable() {
        let to_id = call("integration_send", json!({"app": "Slack", "integration": "slack", "tool": "send_message",
            "arguments": {"channel": "D0ABC1234", "text": "Mando na quinta"}}));
        let done = done_action(&to_id, None, None).unwrap();
        assert_eq!((done.kind, done.target, done.text.as_deref(), done.logo), (DoneKind::Message, None, Some("Mando na quinta"), Some(IntegrationLogo::Slack)));
        let to_mail = call("integration_send", json!({"app": "Gmail", "integration": "google-gmail", "tool": "send_email", "arguments": {"to": ["rafael@x.com"]}}));
        assert_eq!(done_action(&to_mail, None, None).unwrap().target.as_deref(), Some("rafael@x.com"));
        let event = call("integration_send", json!({"app": "Agenda", "integration": "google-calendar", "tool": "create_event", "arguments": {}}));
        let done = done_action(&event, None, None).unwrap();
        assert_eq!((done.kind, done.target.as_deref()), (DoneKind::Integration, Some("Create event")));
    }

    #[test]
    fn a_failure_keeps_the_reason_without_the_code() {
        let done = done_action(&call("close_session", json!({"alvo": "x"})), None, Some("session_not_found: a sessão x não existe")).unwrap();
        assert_eq!(done.failed.as_deref(), Some("a sessão x não existe"));
        assert_eq!(done_text(&done), "Não consegui fechar a sessão x: a sessão x não existe");
        let ok = done_action(&call("send", json!({"alvo": "y", "texto": "oi"})), None, None).unwrap();
        assert_eq!(done_text(&ok), "Recado enviado para y — \"oi\"");
    }
}
