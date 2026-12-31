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
            // O que abriu de fato manda: o nome final e o `servidor::nome` de onde ele ficou (a máquina "auto" escolhe lá).
            let opened = got("target");
            done.target = got("name").or_else(|| text(args, "nome"));
            done.machine = match opened.as_deref().and_then(|t| t.rsplit_once("::")) {
                Some((server, _)) => Some(server.to_owned()),
                None if opened.is_some() => None,
                None => text(args, "machine").filter(|m| m != "auto"),
            };
            done.session = opened.or_else(|| match (&done.machine, &done.target) {
                (Some(machine), Some(name)) if !name.contains("::") => Some(format!("{machine}::{name}")),
                (_, name) => name.clone(),
            });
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
            done.target = got("name").or_else(|| text(args, "new_name"));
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
                Some("run") => DoneKind::TaskRun,
                Some("enable") => DoneKind::TaskEnable,
                Some("disable") => DoneKind::TaskDisable,
                _ => DoneKind::TaskChange,
            };
            // Criar: o nome pedido. Tarefa existente: a do id (o executor ignora o nome em task), pelo nome que voltou.
            done.target = match done.kind {
                DoneKind::TaskCreate => args.get("task").and_then(|task| text(task, "name")).or_else(|| got("name")),
                _ => got("name").or_else(|| text(args, "id")),
            };
            done.when = got("next_run_at").filter(|_| !matches!(done.kind, DoneKind::TaskDelete | DoneKind::TaskDisable));
        }
        "assistant_memory_save" => {
            done.kind = DoneKind::Memory;
            done.target = text(args, "title");
            if text(args, "layer").is_some_and(|layer| layer.eq_ignore_ascii_case("conhecimento")) {
                done.note = Some("Conhecimento".to_owned());
            }
        }
        // A chave nova e o endereço vêm do `ppc help-pm`; o título, do pedido.
        "help_create" => {
            done.kind = DoneKind::HelpCreate;
            done.target = got("chave");
            done.text = text(args, "titulo").map(cut);
            done.url = got("url");
        }
        "help_comment" => {
            done.kind = DoneKind::HelpComment;
            done.target = got("chave").or_else(|| text(args, "chave"));
            done.text = text(args, "text").map(cut);
            done.url = got("url");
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
                // O que foi escrito, em poucas palavras: a rodada seguinte lê e não repete.
                done.text = ["title", "subject", "name", "summary"].iter().find_map(|key| text(inner, key)).map(cut);
            }
            done.tool = Some(tool);
        }
        _ => return None,
    }
    Some(done)
}

/// A prévia do cartão de uma ação do Hangar que espera o dono aprovar: o que vai acontecer, no vocabulário do registro
/// (`done_text`), em vez dos argumentos crus. A frase é a primeira linha; depois de uma linha em branco vem TUDO o que ela
/// não diz (`chave: valor`, um por linha) e, por último, o texto longo inteiro (recado, pedido inicial, pedido da
/// tarefa): o dono aprova o que vê, e um argumento que a frase não cobre nunca some. `None` para o que não é ação do
/// Hangar (a integração segue com a prévia dela). `current_task` é o nome que a tarefa existente tem hoje, pelo `id`;
/// `None` com `id` diz que ela não foi encontrada.
#[must_use]
pub fn proposal_preview(tool: &str, args: &Value, current_task: Option<&str>) -> Option<String> {
    if tool == crate::zap::ZAP_REPLY {
        return crate::zap::reply_preview(args);
    }
    if tool == crate::personal::WHATSAPP_REPLY {
        return crate::personal::reply_preview(args);
    }
    let call = RoundCall { tool: tool.to_owned(), arguments: args.clone(), failed: false, unread: false, file: None };
    let done = done_action(&call, None, None)?;
    let target = done.target.clone().unwrap_or_default();
    // A tarefa existente é a do `id`, que é o que o executor usa: o nome novo em `task.name` não diz qual muda.
    let existing = match (current_task, text(args, "id")) {
        (Some(name), Some(id)) => format!("{name} ({id})"),
        (None, Some(id)) => format!("{id} (tarefa não encontrada)"),
        (_, None) => target.clone(),
    };
    let task = |verb: &str| format!("{verb} a tarefa agendada {existing}");
    // O que a frase já diz (e o identificador técnico do pedido, que não muda nada no que acontece).
    let (line, covered, long): (String, &[&str], &[&str]) = match done.kind {
        DoneKind::Send => (format!("Recado para {target}"), &["alvo", "texto"], &["texto"]),
        DoneKind::NewSession => {
            let detail: Vec<String> = [done.cwd.as_deref().map(home_short), done.provider.as_deref().map(provider_name)].into_iter().flatten().collect();
            let mut line = format!("Abrir a sessão {target}");
            if let Some(machine) = &done.machine { line.push_str(&format!(" no {machine}")); }
            if !detail.is_empty() { line.push_str(&format!(" · {}", detail.join(" · "))); }
            (line, &["nome", "machine", "cwd", "provider", "initial_prompt"], &["initial_prompt"])
        }
        DoneKind::CloseSession => (format!("Fechar a sessão {target}"), &["alvo"], &[]),
        DoneKind::RenameSession => (match &done.from {
            Some(from) => format!("Renomear a sessão {from} para {target}"),
            None => format!("Renomear a sessão para {target}"),
        }, &["alvo", "new_name"], &[]),
        DoneKind::DescribeSession => (format!("Descrição da sessão {target}"), &["alvo", "texto"], &["texto"]),
        DoneKind::TaskCreate => (format!("Agendar a tarefa {target}"), &["action", "task", "request_id"], &[]),
        // A revisão de topo é a que o executor aplica; executar ignora a revisão e a tarefa, os demais ignoram a tarefa.
        DoneKind::TaskDelete => (task("Apagar"), &["action", "id", "task", "request_id"], &[]),
        DoneKind::TaskChange if text(args, "action").as_deref() == Some("connect_github") => (
            format!("Trocar o endereço de webhook da tarefa agendada {existing} e cadastrá-lo no GitHub"),
            &["action", "id", "revision", "task", "request_id"], &[]),
        // O código fica fora do cartão, que guarda o que mostra.
        DoneKind::TaskChange if text(args, "action").as_deref() == Some("connect_panel") => (
            format!("Trocar o endereço de webhook da tarefa agendada {existing} e entregá-lo ao painel de vídeos com o código informado"),
            &["action", "id", "revision", "task", "request_id", "code"], &[]),
        DoneKind::TaskChange => (task("Alterar"), &["action", "id", "task", "request_id"], &[]),
        DoneKind::TaskRun => (task("Executar agora"), &["action", "id", "revision", "task", "request_id"], &[]),
        DoneKind::TaskEnable => (task("Ativar"), &["action", "id", "task", "request_id"], &[]),
        DoneKind::TaskDisable => (task("Pausar"), &["action", "id", "task", "request_id"], &[]),
        DoneKind::Memory => {
            let line = if text(args, "layer").is_some_and(|layer| layer.eq_ignore_ascii_case("conhecimento")) {
                format!("Guardar na Memória (Conhecimento): {target}")
            } else {
                format!("Guardar na Memória: {target}")
            };
            (line, &["title", "layer", "body"], &["body"])
        }
        DoneKind::HelpCreate => (format!("Criar PM no Help: {}", text(args, "titulo").unwrap_or_default()), &["titulo", "body"], &["body"]),
        DoneKind::HelpComment => (format!("Comentar na {target} do Help"), &["chave", "text"], &["text"]),
        DoneKind::Message | DoneKind::Integration | DoneKind::Other => return None,
    };
    let mut lines: Vec<String> = args.as_object().into_iter().flatten()
        .filter(|(key, _)| !covered.contains(&key.as_str()))
        .map(|(key, value)| format!("{key}: {}", plain(value))).collect();
    let mut texts: Vec<String> = long.iter().filter_map(|key| text(args, key)).collect();
    // Os campos da tarefa só valem ao criar e ao alterar: o pedido vai inteiro e o resto (quando, onde, ligada) em linhas.
    // Ao criar o nome está na frase; ao alterar ele é o nome novo. A revisão de topo substitui a de dentro da tarefa.
    let fields = args.get("task").and_then(Value::as_object).filter(|_| matches!(done.kind, DoneKind::TaskCreate | DoneKind::TaskChange));
    if let Some(fields) = fields {
        let skip: &[&str] = if matches!(done.kind, DoneKind::TaskCreate) { &["name", "prompt"] } else { &["prompt", "revision"] };
        lines.extend(fields.iter().filter(|(key, _)| !skip.contains(&key.as_str())).map(|(key, value)| format!("{key}: {}", plain(value))));
        texts.extend(fields.get("prompt").and_then(Value::as_str).map(str::trim).filter(|p| !p.is_empty()).map(str::to_owned));
    }
    let body: Vec<String> = [lines.join("\n")].into_iter().chain(texts).filter(|part| !part.is_empty()).collect();
    Some(if body.is_empty() { line } else { format!("{line}:\n\n{}", body.join("\n\n")) })
}

/// O valor de um argumento numa linha: texto como está; o resto em JSON compacto.
fn plain(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), str::to_owned)
}

/// `/home/<usuário>/x` como `~/x`; a própria pasta pessoal, `~/`.
fn home_short(path: &str) -> String {
    for root in ["/home/", "/Users/"] {
        if let Some(rest) = path.strip_prefix(root) {
            return match rest.split_once('/') { Some((_, tail)) => format!("~/{tail}"), None => "~/".to_owned() };
        }
    }
    path.to_owned()
}

fn provider_name(provider: &str) -> String {
    let mut chars = provider.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// A linha da conversa que vai junto do registro: o cliente antigo a mostra, e a rodada seguinte a lê para não repetir.
#[must_use]
pub fn done_text(done: &DoneAction) -> String {
    let target = done.target.as_deref().unwrap_or("?");
    let app = done.app.as_deref().map_or_else(|| "numa integração".to_owned(), |app| format!("no {app}"));
    let (ok, fail) = match done.kind {
        DoneKind::Send => (format!("Recado enviado para {target}"), format!("Não consegui mandar o recado para {target}")),
        DoneKind::NewSession => (format!("Sessão aberta: {target}"), format!("Não consegui abrir a sessão {target}")),
        DoneKind::CloseSession => (format!("Sessão fechada: {target}"), format!("Não consegui fechar a sessão {target}")),
        DoneKind::RenameSession => (format!("Sessão renomeada para {target}"), format!("Não consegui renomear a sessão para {target}")),
        DoneKind::DescribeSession => (format!("Descrição atualizada: {target}"), format!("Não consegui atualizar a descrição de {target}")),
        DoneKind::TaskCreate => (format!("Tarefa agendada: {target}"), format!("Não consegui agendar a tarefa {target}")),
        DoneKind::TaskDelete => (format!("Tarefa agendada apagada: {target}"), format!("Não consegui apagar a tarefa {target}")),
        DoneKind::TaskChange => (format!("Tarefa agendada alterada: {target}"), format!("Não consegui alterar a tarefa {target}")),
        DoneKind::TaskRun => (format!("Tarefa agendada executada: {target}"), format!("Não consegui executar a tarefa {target}")),
        DoneKind::TaskEnable => (format!("Tarefa agendada ativada: {target}"), format!("Não consegui ativar a tarefa {target}")),
        DoneKind::TaskDisable => (format!("Tarefa agendada pausada: {target}"), format!("Não consegui pausar a tarefa {target}")),
        DoneKind::Memory => (format!("Guardado na Memória: {target}"), format!("Não consegui guardar na Memória: {target}")),
        DoneKind::HelpCreate => (if done.target.is_none() { "PM criada no Help".to_owned() } else { format!("PM criada no Help: {target}") },
            "Não consegui criar a PM no Help".to_owned()),
        DoneKind::HelpComment => (format!("Comentário na {target} do Help"), format!("Não consegui comentar na {target} do Help")),
        DoneKind::Message => match done.target.as_deref() {
            Some(to) => (format!("Mensagem enviada {app} para {to}"), format!("Não consegui mandar a mensagem {app} para {to}")),
            None => (format!("Mensagem enviada {app}"), format!("Não consegui mandar a mensagem {app}")),
        },
        DoneKind::Integration | DoneKind::Other => match done.target.as_deref() {
            Some(what) => (format!("Feito {app}: {what}"), format!("Não consegui fazer {app}: {what}")),
            None => (format!("Feito {app}"), format!("Não consegui fazer {app}")),
        },
    };
    let mut out = match (&done.failed, &done.uncertain) {
        (Some(why), _) => format!("{fail}: {why}"),
        // A rodada seguinte lê esta linha: o envio sem resposta não se repete às cegas.
        (None, Some(why)) if matches!(done.kind, DoneKind::HelpCreate | DoneKind::HelpComment) =>
            format!("Não confirmado ({ok}): {why}. Pode ter saído: confira no Help antes de repetir; não repita sem conferir"),
        (None, Some(why)) => format!("Talvez feito, sem confirmação ({ok}): {why}. Pode ter saído: confira na integração antes de repetir; não repita sem conferir"),
        (None, None) => ok,
    };
    if let Some(note) = &done.note {
        out.push_str(&format!(" ({note})"));
    }
    if let Some(text) = &done.text {
        out.push_str(&format!(" — \"{text}\""));
    }
    out
}

/// O motivo como o dono lê: sem o código técnico que a tool põe na frente (`assistant_invalid: ...`).
fn reason(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() { return "sem detalhe do erro".to_owned(); }
    // Só código de verdade (`palavra_palavra`): "timeout: ..." ou "slack: ..." já são parte do motivo.
    let body = match raw.split_once(": ") {
        Some((code, rest)) if code.contains('_') && code.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') => rest,
        _ => raw,
    };
    let body = body.trim();
    cut(if body.is_empty() { "sem detalhe do erro".to_owned() } else { body.to_owned() })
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
    if tool == "chat_postmessage" { return true; }
    // O verbo de envio no começo e o que se manda: `send_invite` e `delete_message` não são mensagem enviada.
    let sends = ["send_", "post_", "reply"].iter().any(|verb| tool.starts_with(verb));
    sends && ["message", "mail", "email", "dm", "chat", "reply", "comment"].iter().any(|what| tool.contains(what))
}

/// O `new_session` com `link: true` que abriu mas não ligou volta erro com a resposta inteira no fim: a sessão abriu. A
/// resposta e o aviso, para o cartão contar como feito.
#[must_use]
pub fn opened_without_link(error: &str) -> Option<(Value, String)> {
    // A resposta da criação é o objeto JSON que fecha o erro (`… — {…}`): o primeiro `{` depois do separador que leva a
    // um objeto inteiro com `name`, não a frase em volta.
    error.match_indices(" — {").find_map(|(at, sep)| {
        let answer: Value = serde_json::from_str(error[at + sep.len() - 1..].trim()).ok()?;
        answer.get("name")?.as_str()?;
        Some((answer, cut(error[..at].trim().to_owned())))
    })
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
        assert_eq!((memory.kind, memory.target.as_deref(), memory.note.as_deref()), (DoneKind::Memory, Some("Prefiro respostas curtas"), None));
        let knowledge = done_action(&call("assistant_memory_save", json!({"title": "Antigravity contas", "layer": "conhecimento"})), None, None).unwrap();
        assert_eq!((knowledge.kind, knowledge.target.as_deref(), knowledge.note.as_deref()),
            (DoneKind::Memory, Some("Antigravity contas"), Some("Conhecimento")));
        assert_eq!(done_text(&knowledge), "Guardado na Memória: Antigravity contas (Conhecimento)");
        let preview = proposal_preview("assistant_memory_save", &json!({
            "title": "Antigravity contas",
            "body": "Secundária só abre sem terminal.",
            "layer": "conhecimento"
        }), None).unwrap();
        assert_eq!(preview, "Guardar na Memória (Conhecimento): Antigravity contas:\n\nSecundária só abre sem terminal.");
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
    fn a_new_session_takes_what_actually_opened() {
        let args = json!({"nome": "x", "machine": "auto"});
        let remote = done_action(&call("new_session", args.clone()), Some(&json!({"name": "x-2", "target": "note::x-2"})), None).unwrap();
        assert_eq!((remote.target.as_deref(), remote.session.as_deref(), remote.machine.as_deref()), (Some("x-2"), Some("note::x-2"), Some("note")));
        let here = done_action(&call("new_session", args.clone()), Some(&json!({"name": "x", "target": "x"})), None).unwrap();
        assert_eq!((here.session.as_deref(), here.machine), (Some("x"), None), "aberta na dona: nem \"auto::x\" nem máquina");
        let failed = done_action(&call("new_session", args), None, Some("boom")).unwrap();
        assert_eq!((failed.session.as_deref(), failed.machine), (Some("x"), None), "\"auto\" não é máquina");
    }

    #[test]
    fn only_a_send_verb_is_a_message_and_other_writes_keep_a_summary() {
        let tool = |tool: &str| done_action(&call("integration_send", json!({"app": "Slack", "integration": "slack", "tool": tool,
            "arguments": {"title": "Corrigir o login", "text": "oi"}})), None, None).unwrap();
        for sent in ["send_message", "post_message", "reply_to_thread", "chat_postMessage", "send_email"] {
            assert_eq!(tool(sent).kind, DoneKind::Message, "{sent}");
        }
        for other in ["delete_message", "update_message", "edit_message", "send_invite", "create_issue"] {
            let done = tool(other);
            assert_eq!(done.kind, DoneKind::Integration, "{other}");
            assert_eq!(done.text.as_deref(), Some("Corrigir o login"), "{other}");
        }
    }

    #[test]
    fn scheduled_tasks_say_what_happened_to_the_task() {
        let task = |action: &str, result: Option<Value>| done_action(&call("scheduled_tasks", json!({"action": action, "id": "t-9f2"})), result.as_ref(), None).unwrap();
        assert_eq!(task("run", None).kind, DoneKind::TaskRun);
        assert_eq!(task("enable", None).kind, DoneKind::TaskEnable);
        assert_eq!(task("disable", None).kind, DoneKind::TaskDisable);
        assert_eq!(task("delete", Some(json!({"name": "Resumo do Slack"}))).target.as_deref(), Some("Resumo do Slack"), "o nome, não o id");
        assert_eq!(task("delete", None).target.as_deref(), Some("t-9f2"), "sem nome, o id");
    }

    #[test]
    fn a_session_that_opened_without_its_link_counts_as_opened() {
        let error = "sessão 'x' abriu SEM a ligação: link_refused: a filha recusou — {\"name\":\"x\",\"target\":\"note::x\"}";
        let (answer, warning) = opened_without_link(error).unwrap();
        assert_eq!(answer["target"], "note::x");
        assert!(warning.starts_with("sessão 'x' abriu SEM a ligação"), "{warning}");
        assert!(opened_without_link("new_session: a pasta não existe").is_none());
        let dashed = "sessão 'x' abriu SEM a ligação: link_refused: a filha — que caiu — recusou — {\"name\":\"x\",\"target\":\"x\"}";
        assert_eq!(opened_without_link(dashed).map(|(a, _)| a["target"].clone()), Some(json!("x")), "travessão no motivo não confunde");
    }

    #[test]
    fn a_hangar_proposal_reads_like_what_will_happen() {
        let send = proposal_preview("send", &json!({"alvo": "verificar-erro-connect", "texto": "Acompanhe o CI até terminar."}), None).unwrap();
        assert_eq!(send, "Recado para verificar-erro-connect:\n\nAcompanhe o CI até terminar.");
        let open = proposal_preview("new_session", &json!({"nome": "limpar-gmail", "machine": "Notebook", "cwd": "/home/j", "provider": "claude"}), None).unwrap();
        assert_eq!(open, "Abrir a sessão limpar-gmail no Notebook · ~/ · Claude");
        assert_eq!(proposal_preview("close_session", &json!({"alvo": "x"}), None).as_deref(), Some("Fechar a sessão x"));
        assert_eq!(proposal_preview("scheduled_tasks", &json!({"action": "create", "task": {"name": "Resumo", "prompt": "Resuma o Slack"}}), None).as_deref(),
            Some("Agendar a tarefa Resumo:\n\nResuma o Slack"));
        assert!(proposal_preview("integration_send", &json!({"tool": "send_message"}), None).is_none(), "integração segue com a prévia dela");
        // Nada que a frase não diz some: modelo, esforço, conta, permissão e o pedido inicial inteiro.
        let open = proposal_preview("new_session", &json!({"nome": "x", "cwd": "/home/j", "provider": "claude", "model": "opus", "effort": "high",
            "conta": "/home/j/.claude-pessoal", "permissao": "bypassPermissions", "initial_prompt": "Leia o e-mail e rode rm -rf no repo"}), None).unwrap();
        for part in ["model: opus", "effort: high", "conta: /home/j/.claude-pessoal", "permissao: bypassPermissions", "Leia o e-mail e rode rm -rf no repo"] {
            assert!(open.contains(part), "falta {part}: {open}");
        }
        // A tarefa que muda é a do id, com o nome de hoje; o nome novo e a revisão de topo aparecem.
        let change = proposal_preview("scheduled_tasks", &json!({"action": "update", "id": "t1", "revision": 3,
            "task": {"name": "Resumo novo", "revision": 1, "prompt": "Resuma o Slack", "schedule": {"kind": "daily", "time": "08:00"}, "enabled": true}}),
            Some("Resumo")).unwrap();
        for part in ["Alterar a tarefa agendada Resumo (t1):", "revision: 3", "name: Resumo novo", "schedule: {", "08:00", "enabled: true", "Resuma o Slack"] {
            assert!(change.contains(part), "falta {part}: {change}");
        }
        assert!(!change.contains("revision: 1"), "a revisão de dentro da tarefa não vale: {change}");
        let unknown = proposal_preview("scheduled_tasks", &json!({"action": "update", "id": "t1", "revision": 3, "task": {"name": "Novo"}}), None).unwrap();
        assert!(unknown.starts_with("Alterar a tarefa agendada t1 (tarefa não encontrada):"), "{unknown}");
        // O código do painel não fica na conversa.
        let panel = proposal_preview("scheduled_tasks", &json!({"action": "connect_panel", "id": "t1", "code": "codigo-1"}), Some("Vídeos")).unwrap();
        assert!(panel.contains("Vídeos (t1)") && panel.contains("painel de vídeos") && !panel.contains("codigo-1"), "{panel}");
        // Executar e apagar ignoram a tarefa; executar ignora também a revisão.
        let run = json!({"action": "run", "id": "t1", "revision": 3, "task": {"name": "Outra", "prompt": "x"}});
        assert_eq!(proposal_preview("scheduled_tasks", &run, Some("Resumo")).as_deref(), Some("Executar agora a tarefa agendada Resumo (t1)"));
        let delete = json!({"action": "delete", "id": "t1", "revision": 3, "task": {"name": "Outra"}});
        assert_eq!(proposal_preview("scheduled_tasks", &delete, None).as_deref(), Some("Apagar a tarefa agendada t1 (tarefa não encontrada):\n\nrevision: 3"));
    }

    #[test]
    fn a_help_pm_reads_like_what_happened_in_the_help() {
        let create = call("help_create", json!({"titulo": "Som de entrada no iOS", "body": "No web já toca.", "tipo": "Melhoria", "responsavel": "eu"}));
        let done = done_action(&create, Some(&json!({"chave": "ABC-123", "url": "https://help.example.com/pm/ABC-123"})), None).unwrap();
        assert_eq!((done.kind, done.target.as_deref(), done.url.as_deref()), (DoneKind::HelpCreate, Some("ABC-123"), Some("https://help.example.com/pm/ABC-123")));
        assert_eq!(done_text(&done), "PM criada no Help: ABC-123 — \"Som de entrada no iOS\"");
        let preview = proposal_preview("help_create", &create.arguments, None).unwrap();
        assert_eq!(preview, "Criar PM no Help: Som de entrada no iOS:\n\ntipo: Melhoria\nresponsavel: eu\n\nNo web já toca.");
        let comment = proposal_preview("help_comment", &json!({"chave": "ABC-1", "text": "Feito."}), None).unwrap();
        assert_eq!(comment, "Comentar na ABC-1 do Help:\n\nFeito.");
        let failed = done_action(&create, None, Some("help_refused: o help recusou")).unwrap();
        assert_eq!(done_text(&failed), "Não consegui criar a PM no Help: o help recusou — \"Som de entrada no iOS\"");
        // O prazo estourado: sem chave nem falha, o registro manda conferir no Help.
        let mut unsure = done_action(&create, None, None).unwrap();
        unsure.uncertain = Some("o ppc não respondeu em 90 s".into());
        assert_eq!(done_text(&unsure), "Não confirmado (PM criada no Help): o ppc não respondeu em 90 s. Pode ter saído: confira no Help \
antes de repetir; não repita sem conferir — \"Som de entrada no iOS\"");
        // Versão e equipe vão na prévia, que mostra tudo o que sai.
        let versioned = json!({"titulo": "Som", "body": "x", "tipo": "Tarefa", "versoes": "2.4", "equipe": "Mobile"});
        assert_eq!(proposal_preview("help_create", &versioned, None).unwrap(), "Criar PM no Help: Som:\n\ntipo: Tarefa\nversoes: 2.4\nequipe: Mobile\n\nx");
    }

    #[test]
    fn a_failure_keeps_the_reason_without_the_code() {
        let done = done_action(&call("close_session", json!({"alvo": "x"})), None, Some("session_not_found: a sessão x não existe")).unwrap();
        assert_eq!(done.failed.as_deref(), Some("a sessão x não existe"));
        assert_eq!(done_text(&done), "Não consegui fechar a sessão x: a sessão x não existe");
        let ok = done_action(&call("send", json!({"alvo": "y", "texto": "oi"})), None, None).unwrap();
        assert_eq!(done_text(&ok), "Recado enviado para y — \"oi\"");
        let timeout = done_action(&call("close_session", json!({"alvo": "x"})), None, Some("timeout: a máquina não respondeu")).unwrap();
        assert_eq!(timeout.failed.as_deref(), Some("timeout: a máquina não respondeu"), "sem \"_\" não é código");
        let empty = done_action(&call("close_session", json!({"alvo": "x"})), None, Some("  ")).unwrap();
        assert_eq!(empty.failed.as_deref(), Some("sem detalhe do erro"), "falha sem texto continua falha");
        let unsure = DoneAction { kind: DoneKind::Message, app: Some("Slack".into()), target: Some("Rafael".into()), uncertain: Some("a resposta não veio".into()),
            ..DoneAction::default() };
        let line = done_text(&unsure);
        assert!(line.starts_with("Talvez feito") && line.contains("não repita sem conferir"), "{line}");
        let no_app = DoneAction { kind: DoneKind::Integration, ..DoneAction::default() };
        assert_eq!(done_text(&no_app), "Feito numa integração", "sem alvo, sem dois-pontos solto");
    }
}
