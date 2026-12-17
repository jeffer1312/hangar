//! As linhas de "O que ele conferiu" (`Round::steps`): o que a rodada leu e fez, em frases do dia a dia, no
//! lugar das chamadas cruas. Título e detalhe são texto pronto (pt-BR): o app só desenha.
use hangar_api::assistant::{IntegrationLogo, RoundCall, RoundStep, RoundStepApp};
use serde_json::Value;

use crate::media::{MediaKind, media_kind};
use crate::tools::{HangarToolKind, hangar_tool_kind};

/// Preparação da rodada, sem nada a contar ao dono.
const SILENT: [&str; 3] = ["integrations_list", "integration_tools", "hangar_help"];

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

#[derive(Default)]
struct Media {
    audios: usize,
    photos: usize,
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
/// não conta. Argumento que o store cortou (vira texto JSON) não quebra: a linha sai sem o detalhe.
#[must_use]
pub fn round_steps(calls: &[RoundCall], actions: &[RoundCall]) -> Vec<RoundStep> {
    let calls: Vec<&RoundCall> = calls.iter().filter(|call| !call.failed).collect();
    let mut seen = Seen::default();
    let mut proposed_hangar = 0usize;
    for call in &calls {
        read_call(&mut seen, call, &mut proposed_hangar);
    }
    let mut steps: Vec<RoundStep> = seen.order.iter().map(|slot| line(&seen, slot)).collect();
    // A tool do Hangar que não agiu direto virou cartão para o dono aprovar.
    proposed_hangar = proposed_hangar.saturating_sub(actions.iter().filter(|a| acts(&a.tool, &a.arguments)).count());
    steps.extend(actions.iter().filter_map(action_step));
    let count = |tool: &str| calls.iter().filter(|call| call.tool == tool).count();
    let results = [
        (count("assistant_pending_track"), "Anotou", "pendência", "pendências"),
        (count("assistant_pending_resolve"), "Fechou", "pendência", "pendências"),
        (count("assistant_suggest_task"), "Sugeriu", "tarefa", "tarefas"),
        (count("assistant_propose_action") + proposed_hangar, "Propôs", "ação", "ações"),
        (count("assistant_remember"), "Guardou", "nota", "notas"),
    ];
    for (n, verb, one, many) in results {
        if n > 0 {
            steps.push(step(RoundStepApp::Hangar, format!("{verb} {}", plural(n, one, many)), None));
        }
    }
    let mut unique: Vec<RoundStep> = Vec::with_capacity(steps.len());
    for s in steps {
        if !unique.contains(&s) {
            unique.push(s);
        }
    }
    unique
}

fn read_call(seen: &mut Seen, call: &RoundCall, proposed_hangar: &mut usize) {
    let args = &call.arguments;
    match call.tool.as_str() {
        "integration_call" => integration(seen, args),
        "whatsapp_chats" | "whatsapp_read" | "whatsapp_search" => seen.slot(Slot::Whatsapp),
        "assistant_media" => {
            match text(args, "path").and_then(media_kind) {
                Some(MediaKind::Audio) => seen.whatsapp.audios += 1,
                Some(MediaKind::Image) => seen.whatsapp.photos += 1,
                None => {}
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
        "scheduled_tasks" if text(args, "action") == Some("list") => seen.slot(Slot::Scheduled),
        "machines" => seen.slot(Slot::Machines),
        "remote_read" | "remote_list" | "remote_status" => {
            if let Some(machine) = text(args, "machine") && !seen.remote.iter().any(|m| m == machine) {
                seen.remote.push(machine.to_owned());
            }
            seen.slot(Slot::Remote);
        }
        tool if acts(tool, args) => *proposed_hangar += 1,
        tool if SILENT.contains(&tool) || tool.starts_with("assistant_") => {}
        tool => seen.slot(Slot::Other(step(RoundStepApp::Other, humanize(tool), None))),
    }
}

/// Tool do Hangar que age (`HangarToolKind::Act`): na lista de chamadas ela não vira linha (a que agiu vem de
/// `actions`, a outra virou cartão).
fn acts(tool: &str, args: &Value) -> bool {
    hangar_tool_kind(tool, text(args, "action")) == Some(HangarToolKind::Act)
}

fn integration(seen: &mut Seen, args: &Value) {
    let Some(id) = text(args, "integration") else {
        seen.slot(Slot::Other(step(RoundStepApp::Other, "Consulta numa integração".into(), None)));
        return;
    };
    let tool = text(args, "tool").unwrap_or_default();
    let inner = args.get("arguments").unwrap_or(&Value::Null);
    let query = text(inner, "query").or_else(|| text(inner, "q")).unwrap_or_default();
    let logo = IntegrationLogo::from_integration_id(id);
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
        let pick = |keys: [&str; 4]| keys.iter().find_map(|key| text(inner, key)).and_then(day);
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
            let mut parts: Vec<String> = s.after.iter().map(|d| format!("desde {}", short(d))).collect();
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
            if g.filtered {
                parts.push("sem avisos automáticos".into());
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
            if w.audios > 0 {
                parts.push(format!("ouviu {}", plural(w.audios, "áudio", "áudios")));
            }
            if w.photos > 0 {
                parts.push(format!("viu {}", plural(w.photos, "foto", "fotos")));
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

/// O que a tool do Hangar fez direto, como resultado da rodada.
fn action_step(action: &RoundCall) -> Option<RoundStep> {
    let args = &action.arguments;
    let named = |base: &str, key: &str| match text(args, key) {
        Some(name) => format!("{base} {name}"),
        None => base.to_owned(),
    };
    let title = match action.tool.as_str() {
        "new_session" => named("Abriu a sessão", "nome"),
        "send" => text(args, "alvo").map_or_else(|| "Mandou recado a uma sessão".to_owned(), |to| format!("Mandou recado para {to}")),
        "close_session" => named("Fechou a sessão", "alvo"),
        "session_rename" => named("Renomeou a sessão para", "new_name"),
        "session_description" => "Atualizou a descrição de uma sessão".to_owned(),
        "scheduled_tasks" => match text(args, "action") {
            Some("create") => "Agendou uma tarefa".to_owned(),
            Some("delete") => "Apagou uma tarefa agendada".to_owned(),
            _ => "Mudou as tarefas agendadas".to_owned(),
        },
        _ => return None,
    };
    Some(step(RoundStepApp::Hangar, title, None))
}

fn step(app: RoundStepApp, title: String, detail: Option<String>) -> RoundStep {
    RoundStep { app, title, detail }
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

/// `snake_case` ou `kebab-case` como frase: "list_issues" vira "List issues".
fn humanize(name: &str) -> String {
    let spaced = name.replace(['_', '-'], " ");
    let mut chars = spaced.trim().chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// A data do `after:` da busca (Slack `2026-12-15`, Gmail `2026/12/15`), como `AAAA-MM-DD`.
fn after(query: &str) -> Option<String> {
    query.split_whitespace().find_map(|token| token.strip_prefix("after:")).and_then(day)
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
