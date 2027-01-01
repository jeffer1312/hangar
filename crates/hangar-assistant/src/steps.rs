//! As linhas de "O que ele conferiu" (`Round::steps`): o que a rodada leu e fez, em frases do dia a dia, no
//! lugar das chamadas cruas. Título e detalhe são texto pronto (pt-BR): o app só desenha.
use std::collections::HashMap;

use chrono_tz::Tz;
use hangar_api::assistant::{IntegrationLogo, RoundCall, RoundStep, RoundStepApp};
use serde_json::Value;

use crate::media::{MediaKind, media_kind};
use crate::tools::{HangarToolKind, hangar_tool_kind};

/// Preparação da rodada, sem nada a contar ao dono.
const SILENT: [&str; 3] = ["integrations_list", "integration_tools", "hangar_help"];

/// Leituras cuja falha vira linha: o dono vê a fonte que ficou sem conferir. O `integration_call` do Assistente só lê.
const READS: [&str; 16] = [
    "integration_call", "whatsapp_chats", "whatsapp_read", "whatsapp_search", "session_read", "fleet_search", "remote_read",
    "remote_list", "remote_status", "assistant_web_read", "assistant_memory_search", "assistant_memory_read",
    "assistant_journal_search", "assistant_journal_read", "help_search", "help_get",
];

/// Quantos itens a leitura traz: a tentativa com outro tamanho lê o mesmo que a que falhou.
const PAGE_SIZE: [&str; 6] = ["limit", "count", "max_results", "maxResults", "page_size", "pageSize"];

/// A tool que muda a aparência do Assistente, e o argumento do registro dela com o id do Desfazer.
pub const LOOK: &str = "assistant_look";
pub const LOOK_UNDO: &str = "look_undo";

/// O detalhe da linha de uma leitura que falhou.
const UNREAD: &str = "não conseguiu ler";

#[derive(Default)]
struct Slack {
    to_me: bool,
    from_me: bool,
    after: Option<String>,
}

#[derive(Default)]
struct Gmail {
    primary: bool,
    after: Option<String>,
    filtered: bool,
    opened: usize,
}

#[derive(Default)]
struct Calendar {
    from: Option<String>,
    to: Option<String>,
}

#[derive(Default)]
struct Sessions {
    all_machines: bool,
    read: Vec<String>,
    searched: bool,
}

/// Os arquivos abertos, cada um uma vez (`media_file`). O tipo é o da extensão pedida: `RoundCall` não guarda o do
/// arquivo que abriu (um apelido `.jpg` da pasta que aponta para um áudio conta como foto).
#[derive(Default)]
struct Media {
    audios: Vec<String>,
    photos: Vec<String>,
}

/// A ordem em que cada linha apareceu pela primeira vez.
#[derive(PartialEq)]
enum Slot {
    Slack,
    Gmail,
    Calendar,
    Whatsapp,
    Sessions,
    Scheduled,
    Machines,
    Remote,
    Other(RoundStep),
}

#[derive(Default)]
struct Seen {
    order: Vec<Slot>,
    slack: Slack,
    gmail: Gmail,
    calendar: Calendar,
    whatsapp: Media,
    sessions: Sessions,
    remote: Vec<String>,
}

impl Seen {
    fn slot(&mut self, slot: Slot) {
        if !self.order.contains(&slot) {
            self.order.push(slot);
        }
    }
}

/// Monta as linhas a partir das chamadas (`Round::calls`) e das ações diretas (`Round::actions`). A chamada que falhou
/// não conta como feita; a leitura que falhou (`READS`, ou a fonte que não entregou, `RoundCall::unread`) vira, depois
/// das outras, a linha do mesmo app com o detalhe "não conseguiu ler", a menos que a mesma leitura dê certo depois
/// (`same_read`). Argumento que o store cortou (vira texto JSON) não quebra: a linha sai sem o detalhe. `zone` é o
/// fuso da máquina, que decide o dia de cada data da Agenda; `logos` tem cada integração configurada, com o logo do preset
/// dela quando ele tem um; só o id fora dele cai em `IntegrationLogo::from_integration_id`.
#[must_use]
pub fn round_steps(calls: &[RoundCall], actions: &[RoundCall], zone: Tz, logos: &HashMap<String, Option<IntegrationLogo>>) -> Vec<RoundStep> {
    let (mut seen, mut unread) = (Seen::default(), Seen::default());
    let mut proposed_hangar = 0usize;
    for (i, call) in calls.iter().enumerate() {
        if !call.failed {
            read_call(&mut seen, call, &mut proposed_hangar, zone, logos);
        } else if (READS.contains(&call.tool.as_str()) || call.unread) && !calls[i + 1..].iter().any(|later| !later.failed && same_read(call, later)) {
            read_call(&mut unread, call, &mut 0, zone, logos);
        }
    }
    let calls: Vec<&RoundCall> = calls.iter().filter(|call| !call.failed).collect();
    let mut steps: Vec<RoundStep> = seen.order.iter().map(|slot| line(&seen, slot)).collect();
    steps.extend(unread.order.iter().map(|slot| RoundStep { detail: Some(UNREAD.to_owned()), ..line(&unread, slot) }));
    // A tool do Hangar que não agiu direto virou cartão para o dono aprovar.
    proposed_hangar = proposed_hangar.saturating_sub(actions.iter().filter(|a| acts(&a.tool, &a.arguments)).count());
    // A ação repetida conta ("Agendou 2 tarefas"): as linhas não somem por serem iguais.
    let mut done: Vec<(&RoundCall, String, usize)> = Vec::new();
    for action in actions {
        let Some(key) = action_title(action, 1) else { continue };
        match done.iter_mut().find(|(_, seen_key, _)| *seen_key == key) {
            Some((_, _, n)) => *n += 1,
            None => done.push((action, key, 1)),
        }
    }
    steps.extend(done.iter().filter_map(|(action, _, n)| action_title(action, *n)).map(|title| step(RoundStepApp::Hangar, title, None)));
    // O Desfazer da última mudança volta as da rodada; se o dono mexeu no meio, só as de depois dele.
    if let Some(action) = actions.iter().rev().find(|action| action.tool == LOOK) {
        let look_undo = text(&action.arguments, LOOK_UNDO).map(str::to_owned);
        steps.push(RoundStep { look_undo, ..step(RoundStepApp::Hangar, "Mudou a aparência".to_owned(), None) });
    }
    let count = |tool: &str| calls.iter().filter(|call| call.tool == tool).count();
    let results = [
        (count("assistant_pending_track"), "Anotou", "pendência", "pendências"),
        (count("assistant_pending_resolve"), "Fechou", "pendência", "pendências"),
        (count("assistant_suggest_task"), "Sugeriu", "tarefa", "tarefas"),
        // A proposta que saiu direto por ordem do dono (`integration_send`) já é linha de ação, não proposta.
        (count("assistant_propose_action").saturating_sub(actions.iter().filter(|a| a.tool == "integration_send").count()) + proposed_hangar,
            "Propôs", "ação", "ações"),
        (count("assistant_remember"), "Guardou", "nota", "notas"),
        (actions.iter().filter(|a| a.tool == "assistant_memory_save").count(), "Guardou na Memória", "nota", "notas"),
        (count("assistant_journal_update"), "Atualizou no diário", "item", "itens"),
    ];
    for (n, verb, one, many) in results {
        if n > 0 {
            steps.push(step(RoundStepApp::Hangar, format!("{verb} {}", plural(n, one, many)), None));
        }
    }
    steps
}

/// O que a chamada lê, para o "lendo …" da rodada em curso: o nome da integração (`names`, id → nome configurado) ou a
/// parte do Hangar. `None` para a que não lê nada que o dono reconheça (preparação, escrita do Assistente, ação).
#[must_use]
pub fn reading_source(call: &RoundCall, names: &HashMap<String, String>) -> Option<String> {
    let args = &call.arguments;
    Some(match call.tool.as_str() {
        "integration_call" => {
            let id = text(args, "integration")?;
            names.get(id).cloned().unwrap_or_else(|| id.to_owned())
        }
        "assistant_media" if text(args, "integration").is_some() => {
            let id = text(args, "integration")?;
            names.get(id).cloned().unwrap_or_else(|| id.to_owned())
        }
        "whatsapp_chats" | "whatsapp_read" | "whatsapp_search" | "assistant_media" => "WhatsApp".to_owned(),
        "sessions" | "session_read" | "fleet_search" => "suas sessões".to_owned(),
        "help_search" | "help_get" => "o Help".to_owned(),
        "scheduled_tasks" if !acts("scheduled_tasks", args) => "suas tarefas agendadas".to_owned(),
        "machines" | "remote_read" | "remote_list" | "remote_status" => "suas máquinas".to_owned(),
        "assistant_memory_search" | "assistant_memory_read" => "sua memória".to_owned(),
        "assistant_journal_search" | "assistant_journal_read" => "seu diário".to_owned(),
        "assistant_web_read" => text(args, "url").and_then(domain).unwrap_or_else(|| "uma página".to_owned()),
        _ => return None,
    })
}

fn read_call(seen: &mut Seen, call: &RoundCall, proposed_hangar: &mut usize, zone: Tz, logos: &HashMap<String, Option<IntegrationLogo>>) {
    let args = &call.arguments;
    match call.tool.as_str() {
        "integration_call" => integration(seen, args, zone, logos),
        "whatsapp_chats" | "whatsapp_read" | "whatsapp_search" => seen.slot(Slot::Whatsapp),
        // O anexo do Slack é leitura da integração dele, não do WhatsApp.
        "assistant_media" if text(args, "integration").is_some() => {
            let id = text(args, "integration").unwrap_or_default();
            let logo = logos.get(id).copied().unwrap_or_else(|| IntegrationLogo::from_integration_id(id));
            let (app, title) = if logo == Some(IntegrationLogo::Slack) {
                (RoundStepApp::Slack, "Anexos no Slack".to_owned())
            } else {
                (RoundStepApp::Other, format!("Anexos em {}", humanize(id)))
            };
            seen.slot(Slot::Other(step(app, title, None)));
        }
        "assistant_media" => {
            if let Some(file) = media_file(call) {
                // Com o argumento cortado pelo store, vale a extensão do arquivo resolvido.
                let opened = match media_kind(text(args, "path").unwrap_or(file)) {
                    Some(MediaKind::Audio) => Some(&mut seen.whatsapp.audios),
                    Some(MediaKind::Image) => Some(&mut seen.whatsapp.photos),
                    None => None,
                };
                if let Some(opened) = opened && !opened.iter().any(|f| f == file) {
                    opened.push(file.to_owned());
                }
            }
            seen.slot(Slot::Whatsapp);
        }
        "sessions" => {
            seen.sessions.all_machines |= args.get("all_machines").and_then(Value::as_bool) == Some(true);
            seen.slot(Slot::Sessions);
        }
        "session_read" => {
            if let Some(target) = text(args, "alvo") && !seen.sessions.read.iter().any(|t| t == target) {
                seen.sessions.read.push(target.to_owned());
            }
            seen.slot(Slot::Sessions);
        }
        "fleet_search" => {
            seen.sessions.searched = true;
            seen.slot(Slot::Sessions);
        }
        "scheduled_tasks" if !acts("scheduled_tasks", args) => seen.slot(Slot::Scheduled),
        "machines" => seen.slot(Slot::Machines),
        "remote_read" | "remote_list" | "remote_status" => {
            if let Some(machine) = text(args, "machine") && !seen.remote.iter().any(|m| m == machine) {
                seen.remote.push(machine.to_owned());
            }
            seen.slot(Slot::Remote);
        }
        "assistant_memory_search" | "assistant_memory_read" => seen.slot(Slot::Other(step(RoundStepApp::Hangar, "Memória do Hangar".into(), None))),
        "assistant_journal_search" | "assistant_journal_read" => seen.slot(Slot::Other(step(RoundStepApp::Hangar, "Diário do Assistente".into(), None))),
        "help_search" | "help_get" => seen.slot(Slot::Other(step(RoundStepApp::Other, "PMs no Help".into(), None))),
        "assistant_web_read" => {
            let title = text(args, "url").and_then(domain).map_or_else(|| "Página na web".to_owned(), |host| format!("Página {host}"));
            seen.slot(Slot::Other(step(RoundStepApp::Other, title, None)));
        }
        tool if acts(tool, args) || tool == crate::personal::WHATSAPP_REPLY => *proposed_hangar += 1,
        tool if SILENT.contains(&tool) || tool.starts_with("assistant_") => {}
        tool => seen.slot(Slot::Other(step(RoundStepApp::Other, humanize(tool), None))),
    }
}

/// A mesma leitura: mesma tool, com o que ela leu igual (integração, tool e consulta; conversa; alvo; arquivo
/// resolvido). Outra consulta ou outro arquivo que deu certo não lê o que faltou, como no `media_read` do servidor.
fn same_read(a: &RoundCall, b: &RoundCall) -> bool {
    a.tool == b.tool && read_key(a) == read_key(b)
}

fn read_key(call: &RoundCall) -> Vec<Value> {
    let args = &call.arguments;
    // Cortado pelo store, o trecho que ficou é o que se compara.
    if args.is_string() {
        return vec![args.clone()];
    }
    let pick = |keys: &[&str]| -> Vec<Value> { keys.iter().map(|key| text(args, key).map_or(Value::Null, Value::from)).collect() };
    match call.tool.as_str() {
        // A tool da integração lê pelos argumentos dela (consulta, período, id, cursor), menos o tamanho da página.
        "integration_call" => {
            let mut inner = args.get("arguments").and_then(Value::as_object).cloned().unwrap_or_default();
            inner.retain(|key, _| !PAGE_SIZE.contains(&key.as_str()));
            let mut key = pick(&["integration", "tool"]);
            key.push(Value::Object(inner));
            key
        }
        "whatsapp_read" => pick(&["chat", "since", "until", "before_id"]),
        "whatsapp_search" | "fleet_search" => pick(&["query", "chat"]),
        "session_read" => pick(&["alvo"]),
        "remote_read" | "remote_list" | "remote_status" => pick(&["machine", "root", "path"]),
        "assistant_media" if text(args, "integration").is_some() => pick(&["integration", "file_id"]),
        "assistant_media" => vec![media_file(call).map_or(Value::Null, Value::from)],
        "assistant_web_read" => pick(&["url"]),
        "assistant_journal_read" => pick(&["id"]),
        "assistant_journal_search" => pick(&["query", "status"]),
        "help_search" => pick(&["query", "responsavel", "categoria", "tipo"]),
        "help_get" => pick(&["chave"]),
        _ => Vec::new(),
    }
}

/// O arquivo da mídia: o que o servidor resolveu (`RoundCall::file`); na rodada sem ele, o caminho pedido.
fn media_file(call: &RoundCall) -> Option<&str> {
    call.file.as_deref().or_else(|| text(&call.arguments, "path"))
}

/// Tool do Hangar que age (`HangarToolKind::Act`): na lista de chamadas ela não vira linha (a que agiu vem de
/// `actions`, a outra virou cartão).
fn acts(tool: &str, args: &Value) -> bool {
    // Cortada sem a `action` à vista, a agenda pode ter só listado: a linha não inventa uma proposta.
    if tool == "scheduled_tasks" && args.is_string() && action_arg(args).is_none() {
        return false;
    }
    hangar_tool_kind(tool, action_arg(args)) == Some(HangarToolKind::Act)
}

/// O argumento `action`; do argumento que o store cortou (texto JSON compacto), o que aparece no trecho que ficou.
fn action_arg(args: &Value) -> Option<&str> {
    match args {
        Value::String(cut) => cut.split_once(r#""action":""#)?.1.split_once('"').map(|(action, _)| action),
        _ => text(args, "action"),
    }
}

fn integration(seen: &mut Seen, args: &Value, zone: Tz, logos: &HashMap<String, Option<IntegrationLogo>>) {
    let Some(id) = text(args, "integration") else {
        seen.slot(Slot::Other(step(RoundStepApp::Other, "Consulta numa integração".into(), None)));
        return;
    };
    let tool = text(args, "tool").unwrap_or_default();
    let inner = args.get("arguments").unwrap_or(&Value::Null);
    let query = text(inner, "query").or_else(|| text(inner, "q")).unwrap_or_default();
    let logo = logos.get(id).copied().unwrap_or_else(|| IntegrationLogo::from_integration_id(id));
    if logo == Some(IntegrationLogo::Slack) && tool == "search_messages" {
        let slack = &mut seen.slack;
        slack.to_me |= query.contains("to:me");
        slack.from_me |= query.contains("from:me");
        slack.after = earliest(slack.after.take(), after(query));
        seen.slot(Slot::Slack);
    } else if logo == Some(IntegrationLogo::Gmail) {
        let gmail = &mut seen.gmail;
        if tool.starts_with("search") || tool.starts_with("list") {
            gmail.primary |= query.contains("category:primary");
            gmail.filtered |= query.contains("-from:");
            gmail.after = earliest(gmail.after.take(), after(query));
        } else {
            gmail.opened += 1;
        }
        seen.slot(Slot::Gmail);
    } else if logo == Some(IntegrationLogo::GoogleCalendar) {
        let pick = |keys: [&str; 4]| keys.iter().find_map(|key| text(inner, key)).and_then(|raw| local_day(raw, zone));
        let calendar = &mut seen.calendar;
        calendar.from = earliest(calendar.from.take(), pick(["timeMin", "time_min", "startTime", "start_time"]));
        calendar.to = latest(calendar.to.take(), pick(["timeMax", "time_max", "endTime", "end_time"]));
        seen.slot(Slot::Calendar);
    } else {
        let app = if logo == Some(IntegrationLogo::Slack) { RoundStepApp::Slack } else { RoundStepApp::Other };
        let title = if tool.is_empty() { humanize(id) } else { humanize(tool) };
        seen.slot(Slot::Other(step(app, title, Some(id.to_owned()))));
    }
}

fn line(seen: &Seen, slot: &Slot) -> RoundStep {
    match slot {
        Slot::Slack => {
            let s = &seen.slack;
            let title = if s.to_me {
                "Mensagens no Slack para você"
            } else if s.from_me {
                "Mensagens que você mandou no Slack"
            } else {
                "Mensagens no Slack"
            };
            // O `after:` do Slack não inclui o próprio dia (o do Gmail inclui).
            let mut parts: Vec<String> = s.after.iter().map(|d| format!("depois de {}", short(d))).collect();
            if s.to_me && s.from_me {
                parts.push("e as que você mandou".into());
            }
            step(RoundStepApp::Slack, title.into(), joined(parts))
        }
        Slot::Gmail => {
            let g = &seen.gmail;
            let first: Vec<String> = g.primary.then(|| "principal".to_owned()).into_iter()
                .chain(g.after.iter().map(|d| format!("desde {}", short(d))))
                .collect();
            let mut parts = Vec::new();
            if !first.is_empty() {
                parts.push(first.join(", "));
            }
            // O `-from:` é o remetente que o dono pediu para não ler (prompt), não um filtro de avisos automáticos.
            if g.filtered {
                parts.push("com remetentes excluídos".into());
            }
            if g.opened > 0 {
                parts.push(format!("abriu {}", plural(g.opened, "conversa", "conversas")));
            }
            step(RoundStepApp::Gmail, "Caixa de entrada do Gmail".into(), joined(parts))
        }
        Slot::Calendar => {
            let c = &seen.calendar;
            let detail = match (&c.from, &c.to) {
                (Some(from), Some(to)) if from == to => Some(format!("dia {}", short(from))),
                (Some(from), Some(to)) => Some(format!("de {} a {}", short(from), short(to))),
                (Some(from), None) => Some(format!("desde {}", short(from))),
                (None, Some(to)) => Some(format!("até {}", short(to))),
                (None, None) => None,
            };
            step(RoundStepApp::Calendar, "Agenda".into(), detail)
        }
        Slot::Whatsapp => {
            let w = &seen.whatsapp;
            let mut parts = Vec::new();
            if !w.audios.is_empty() {
                parts.push(format!("ouviu {}", plural(w.audios.len(), "áudio", "áudios")));
            }
            if !w.photos.is_empty() {
                parts.push(format!("viu {}", plural(w.photos.len(), "foto", "fotos")));
            }
            step(RoundStepApp::Whatsapp, "Conversas do WhatsApp".into(), joined(parts))
        }
        Slot::Sessions => {
            let s = &seen.sessions;
            let mut parts = Vec::new();
            if s.all_machines {
                parts.push("em todas as máquinas".to_owned());
            }
            if !s.read.is_empty() {
                parts.push(format!("leu a conversa de {}", s.read.join(", ")));
            }
            if s.searched {
                parts.push("buscou nas conversas".into());
            }
            step(RoundStepApp::Hangar, "Sessões abertas".into(), joined(parts))
        }
        Slot::Scheduled => step(RoundStepApp::Hangar, "Tarefas agendadas".into(), None),
        Slot::Machines => step(RoundStepApp::Hangar, "Máquinas".into(), None),
        Slot::Remote => step(RoundStepApp::Hangar, "Arquivos de outra máquina".into(), joined(vec![seen.remote.join(", ")])),
        Slot::Other(step) => step.clone(),
    }
}

/// O que a tool do Hangar fez direto `n` vezes, como resultado da rodada.
fn action_title(action: &RoundCall, n: usize) -> Option<String> {
    let args = &action.arguments;
    let times = |title: String| if n == 1 { title } else { format!("{title} ({n} vezes)") };
    let named = |base: &str, key: &str| times(match text(args, key) {
        Some(name) => format!("{base} {name}"),
        None => base.to_owned(),
    });
    Some(match action.tool.as_str() {
        "new_session" => named("Abriu a sessão", "nome"),
        "send" => match (text(args, "alvo"), n) {
            (Some(to), 1) => format!("Mandou recado para {to}"),
            (Some(to), n) => format!("Mandou {n} recados para {to}"),
            (None, 1) => "Mandou recado a uma sessão".to_owned(),
            (None, n) => format!("Mandou {n} recados a sessões"),
        },
        "close_session" => named("Fechou a sessão", "alvo"),
        "integration_send" => times(format!("Fez em {}: {}", text(args, "app").unwrap_or("uma integração"),
            text(args, "tool").map_or_else(|| "uma ação".to_owned(), |tool| humanize(tool).to_lowercase()))),
        "session_rename" => named("Renomeou a sessão para", "new_name"),
        "session_description" => times("Atualizou a descrição de uma sessão".to_owned()),
        crate::zap::ZAP_REPLY => times("Respondeu no WhatsApp do agente".to_owned()),
        crate::zap::ZAP_NOTIFY => times("Avisou você pelo WhatsApp do agente".to_owned()),
        "scheduled_tasks" => match (action_arg(args), n) {
            (Some("create"), 1) => "Agendou uma tarefa".to_owned(),
            (Some("create"), n) => format!("Agendou {n} tarefas"),
            (Some("delete"), 1) => "Apagou uma tarefa agendada".to_owned(),
            (Some("delete"), n) => format!("Apagou {n} tarefas agendadas"),
            _ => "Mudou as tarefas agendadas".to_owned(),
        },
        _ => return None,
    })
}

fn step(app: RoundStepApp, title: String, detail: Option<String>) -> RoundStep {
    RoundStep { app, title, detail, look_undo: None }
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn joined(parts: Vec<String>) -> Option<String> {
    let parts: Vec<String> = parts.into_iter().filter(|p| !p.is_empty()).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// O host de um endereço, sem `www.`: "https://www.x.com/a?b" vira "x.com".
fn domain(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let host = if host.starts_with('[') { host.split_inclusive(']').next()? } else { host.split(':').next()? };
    let host = host.trim_start_matches("www.").to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

/// `snake_case` ou `kebab-case` como frase: "list_issues" vira "List issues".
fn humanize(name: &str) -> String {
    let spaced = name.replace(['_', '-'], " ");
    let mut chars = spaced.trim().chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// A data do `after:` da busca (Slack `AAAA-MM-DD`, Gmail `AAAA/MM/DD`), como `AAAA-MM-DD`.
fn after(query: &str) -> Option<String> {
    query.split_whitespace().find_map(|token| token.strip_prefix("after:")).and_then(day)
}

/// O dia de uma data da Agenda no fuso da máquina: com hora (RFC 3339), convertida; só o dia, como veio.
fn local_day(raw: &str, zone: Tz) -> Option<String> {
    match crate::parse_stamp(raw) {
        Some(at) => Some(at.with_timezone(&zone).format("%Y-%m-%d").to_string()),
        None => day(raw),
    }
}

/// `AAAA-MM-DD` do começo de uma data (com hora ou não, `-` ou `/`); ilegível é `None`.
fn day(raw: &str) -> Option<String> {
    let head = raw.get(..10)?;
    let mut parts = head.split(['-', '/']);
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    (digits(y, 4) && digits(m, 2) && digits(d, 2) && parts.next().is_none()).then(|| format!("{y}-{m}-{d}"))
}

/// `AAAA-MM-DD` como "DD/MM".
fn short(day: &str) -> String {
    format!("{}/{}", &day[8..10], &day[5..7])
}

fn earliest(a: Option<String>, b: Option<String>) -> Option<String> {
    a.into_iter().chain(b).min()
}

fn latest(a: Option<String>, b: Option<String>) -> Option<String> {
    a.into_iter().chain(b).max()
}
