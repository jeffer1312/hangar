//! Mãe que ficou à espera das filhas enquanto nada mais roda, nem nela nem nelas: ninguém a acordaria.
//! Ela recebe um aviso, um por parada. Quem diz que nada roda é o processo ou o motor, nunca o texto da sessão.
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use hangar_api::chat::{ChatEvent, ChatKind};
use hangar_api::session::SessionRow;
use hangar_delegation::coord_marker::is_coord_only_reply;
use regex::Regex;
use serde_json::json;
use tokio::task::JoinHandle;

use super::link_return::{rested_before, user_request};
use super::link_state::blocking;
use super::notice_hold::needs_answer;
use super::service::GroupService;
use crate::list::procs::{ProcessView, SystemProcs};
use crate::list::hub::current_orq_groups;
use crate::list::reply::{may_await, tail_events};
use crate::owner_ask::{dismissed, waits_owner};
use crate::routes::AppState;
use crate::session_write::{input, message_source::MessageContext};
use crate::state::monitor::wall_now;
use crate::transcript::Provider;

const ROUND: Duration = Duration::from_secs(30);
/// Todas paradas há tanto tempo, em segundos.
const STILL: f64 = 300.0;
/// A espera que pode ser legítima (algo de fora, ou sem a marca) só é cobrada depois disto, em segundos: antes, quase sempre
/// o que ela espera chega sozinho. Fica dentro da 1 h do cache do modelo, para o aviso não reler a conversa inteira.
const LONG: f64 = 1800.0;
const TAIL: usize = 200;
/// Quanto da última resposta de cada filha vai no aviso, em `char`.
const REPLY_CHARS: usize = 200;
/// Os apps levam `[painel: …]` à aba Avisos; o nome também diz que esta parada já foi avisada.
const PREFIX: &str = "[painel: espera]";
/// Mãe já examinada só volta a ser olhada depois disto: o exame lê transcripts e consulta o GitLab ou o GitHub.
const LOOK_AGAIN: f64 = 300.0;
const EVENT: &str = "rust.idle_parent_failed";

pub fn spawn(st: Arc<AppState>) -> JoinHandle<()> {
    let boot = wall_now();
    tokio::spawn(async move {
        // Pânico não pode parar a vigia de vez e calado.
        loop {
            let mut inner = crate::AbortOnDrop(tokio::spawn(run(st.clone(), boot)));
            if !matches!(&(&mut inner.0).await, Err(e) if e.is_panic()) { return; }
            st.diag.report(EVENT, "", "idle_parent_panicked", "vigia da mãe parada caiu; recomeça");
        }
    })
}

async fn run(st: Arc<AppState>, boot: f64) {
    let (mut told, mut later) = (HashMap::new(), HashMap::new());
    loop {
        tokio::time::sleep(ROUND).await;
        round(&st, boot, &mut told, &mut later).await;
    }
}

/// `told`: a parada já avisada de cada mãe, até a mensagem chegar ao transcript. `later`: quando a mãe volta a ser olhada.
/// `boot`: a lista de subagentes e tarefas não sobrevive ao servidor, e quem parou antes dele pode ter algo rodando.
async fn round(st: &Arc<AppState>, boot: f64, told: &mut HashMap<String, Option<f64>>, later: &mut HashMap<String, f64>) {
    // No Windows os comandos da sessão não são reconhecidos (`shells_of`), e tudo pareceria parado.
    if cfg!(windows) || !crate::coordination_beta::enabled(st) { return; }
    // O retorno das filhas mantém a lista viva enquanto houver alguma ligada.
    let Some(rows) = st.hub.observe().rows() else { return };
    let (now, orq) = (wall_now(), current_orq_groups(st));
    later.retain(|_, at| now < *at);
    told.retain(|name, at| rows.iter().any(|row| &row.name == name && row.last_reply_at == *at));
    let free = |row: &SessionRow| still(row, now) && row.last_reply_at.is_some_and(|at| at > boot)
        && !waits_owner(row) && !dismissed(&st.accounts.env.home, row);
    for parent in rows.iter().filter(|row| may_await(row, &orq) && free(row)) {
        if told.contains_key(&parent.name) || later.contains_key(&parent.name) { continue; }
        let children = descendants(&rows, &parent.name);
        if children.is_empty() || !children.iter().all(|child| free(child)) { continue; }
        let idle = std::iter::once(&parent).chain(&children).map(|row| idle_for(row, now)).fold(f64::MAX, f64::min);
        later.insert(parent.name.clone(), now + LOOK_AGAIN);
        // Filha de outra máquina, fora da lista ou com o vínculo ilegível: daqui não se sabe se ela trabalha.
        let mut seen = true;
        for row in std::iter::once(&parent).chain(&children) {
            seen &= linked_to(st.groups.as_deref(), &row.name).await.is_some_and(|linked| linked.iter().all(|name| children.iter().any(|child| &child.name == name)));
        }
        if !seen { continue; }
        let Some(mut own) = last_stop(parent).await else { continue };
        if already_told(&own, idle) || !waits(&own.reply, idle) { continue; }
        let mut replies = Vec::new();
        for child in &children {
            let Some(stop) = last_stop(child).await else { break };
            replies.push((child.name.as_str(), stop));
        }
        if replies.len() != children.len() { continue; }
        let mut quiet = true;
        for row in std::iter::once(&parent).chain(&children) {
            if !nothing_runs(st, row).await { quiet = false; break; }
        }
        if !quiet { continue; }
        // Por último, porque sai da máquina: a revisão da branch de cada sessão, no GitLab ou no GitHub.
        own.review = review_of(parent).await;
        for (child, (_, stop)) in children.iter().zip(&mut replies) { stop.review = review_of(child).await; }
        if !stuck(&own, &replies, idle) { continue; }
        // A leitura demora: alguém pode ter voltado a trabalhar nesse meio.
        let same = st.hub.observe().rows().is_some_and(|rows| std::iter::once(&parent).chain(&children).all(|old|
            rows.iter().any(|row| row.name == old.name && row.state == "idle" && row.last_reply_at == old.last_reply_at && !waits_owner(row))));
        if !same { continue; }
        told.insert(parent.name.clone(), parent.last_reply_at);
        let text = notice(&own, &replies, idle);
        let (status, _) = MessageContext::automation(st, true).scope(input::deliver_conversation(st, &parent.name, &text, false)).await;
        if status.is_success() {
            st.diag.record_line(json!({"evento": "rust.idle_parent_told", "nivel": "ok", "sessao": parent.name, "codigo": "idle_parent_told"}));
        } else {
            told.remove(&parent.name);
            st.diag.report(EVENT, &parent.name, &format!("idle_parent_not_told:{}", status.as_u16()), "o aviso à mãe parada não entrou");
        }
    }
}

/// As filhas que o arquivo da sessão guarda, inclusive as de outra máquina; `None` quando ele está lá e não foi lido.
async fn linked_to(groups: Option<&GroupService>, name: &str) -> Option<Vec<String>> {
    let Some(groups) = groups else { return Some(Vec::new()) };
    match groups.link_strict(name).await {
        Ok(sidecar) => Some(sidecar.map(|s| s.linked_children).unwrap_or_default()),
        Err(error) => {
            tracing::warn!(code = "idle_parent_links_unread", session = name, %error, "vigia da mãe parada: as filhas ligadas não foram lidas");
            None
        }
    }
}

/// Filhas, netas e as de baixo: a mãe espera por todas.
fn descendants<'a>(rows: &'a [SessionRow], parent: &str) -> Vec<&'a SessionRow> {
    let mut found: Vec<&'a SessionRow> = Vec::new();
    let (mut of, mut next) = (parent, 0);
    loop {
        for row in rows.iter().filter(|row| row.linked_by.as_deref() == Some(of)) {
            if row.name != parent && !found.iter().any(|seen| seen.name == row.name) { found.push(row); }
        }
        let Some(&row) = found.get(next) else { return found };
        (of, next) = (&row.name, next + 1);
    }
}

fn still(row: &SessionRow, now: f64) -> bool {
    row.state == "idle" && row.problema.is_none() && !row.limited && row.pending_questions == 0 && row.queue_waiting == 0 && row.subagents_running == 0
        && !row.loop_status.as_deref().is_some_and(|s| crate::loops::store::ACTIVE.contains(&s))
        && row.last_reply_at.is_some() && idle_for(row, now) >= STILL
}

fn idle_for(row: &SessionRow, now: f64) -> f64 { now - row.last_reply_at.into_iter().chain(row.last_activity).fold(f64::MIN, f64::max) }

/// Como a conversa parou.
#[derive(Debug, Default, PartialEq)]
struct Stop {
    reply: String,
    at: f64,
    /// A parada responde a este mesmo aviso.
    told: bool,
    /// Depois do aviso, uma tarefa que ela deixou acabou e a acordou: ela pode estar à espera de outra coisa.
    woken: bool,
    review: Review,
}

/// O PR ou MR da branch da sessão, lido no provedor.
#[derive(Clone, Debug, Default, PartialEq)]
enum Review {
    /// Sem revisão nesta branch, sem login ou host desconhecido: só o texto diz se ela espera uma.
    #[default]
    Unknown,
    /// Aberta e andando: esperar é o certo.
    Open,
    /// Aberta e travada até alguém agir, com o motivo.
    Blocked(String),
    /// Mesclada, com o endereço.
    Merged(String),
    /// O provedor não respondeu.
    Unread,
}

fn review_from(state: &str, pipeline: Option<&str>, conflicts: Option<bool>, url: &str) -> Review {
    match state {
        "open" if conflicts == Some(true) => Review::Blocked(format!("{url} está com conflito")),
        "open" if pipeline == Some("failed") => Review::Blocked(format!("{url} está com a pipeline vermelha")),
        "open" => Review::Open,
        "merged" => Review::Merged(url.to_owned()),
        _ => Review::Unknown,
    }
}

async fn review_of(row: &SessionRow) -> Review {
    let Some(dir) = row.git_cwd.as_deref().or(row.worktree_path.as_deref()).or(row.cwd.as_deref()) else { return Review::Unknown };
    match hangar_reviews::latest(&hangar_workspace::real(std::path::Path::new(dir))).await {
        Ok(found) => found.summary.map_or(Review::Unknown, |s| review_from(&s.state, s.pipeline.as_deref(), s.conflicts, &s.url)),
        Err(error) => {
            tracing::warn!(code = error.code, session = %row.name, "vigia da mãe parada: a revisão da branch não foi lida");
            Review::Unread
        }
    }
}

fn stop_of(events: &[(f64, ChatEvent)]) -> Option<Stop> {
    let text = |ev: &ChatEvent| ev.text.as_deref().unwrap_or_default().trim_start().to_owned();
    let (at, reply) = events.iter().rev().find(|(_, ev)| ev.kind == ChatKind::AssistantMsg && !text(ev).is_empty())?;
    // A resposta do modo noite não é pedido, mas depois dela a parada é outra.
    let asked = events.iter().rposition(|(_, ev)| user_request(ev) || ev.kind == ChatKind::UserMsg && hangar_night::is_answer(&text(ev)));
    let told = asked.is_some_and(|i| text(&events[i].1).starts_with(PREFIX));
    let woken = told && {
        let after: Vec<ChatEvent> = events[asked.unwrap_or_default()..].iter().map(|(_, ev)| ev.clone()).collect();
        (0..after.len()).any(|i| rested_before(&after, i).is_some())
    };
    Some(Stop { reply: text(reply), at: *at, told, woken, review: Review::Unknown })
}

async fn last_stop(row: &SessionRow) -> Option<Stop> {
    let (provider, jsonl) = (Provider::parse(&row.provider)?, std::path::PathBuf::from(row.jsonl.as_deref()?));
    blocking(move || tail_events(provider, &jsonl, None, TAIL)).await.ok().and_then(|events| stop_of(&events))
}

/// A frase diz que espera: uma build, que pode ser de um serviço que o Hangar não lê, ou (`review`) uma revisão ou merge.
fn says_it_waits(text: &str, review: bool) -> bool {
    static BUILD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(CI|builds?|pipelines?|deploys?)\b").unwrap());
    static REVIEW: LazyLock<Regex> = LazyLock::new(|| Regex::new(
        r"(?i)\b(MRs?|PRs?|merges?|merge requests?|pull requests?|reviews?|revis(ão|ões|or|ores))\b").unwrap());
    static WAITING: LazyLock<Regex> = LazyLock::new(|| Regex::new(
        r"(?i)\b(aguard\w*|esper\w*|faltam?|em andamento|rodando|na fila|wait\w*|await\w*|running)\b").unwrap());
    text.split(['\n', '.', ';']).any(|part| WAITING.is_match(part) && (BUILD.is_match(part) || review && REVIEW.is_match(part)))
}

/// A frase cita outra revisão, por número, ou outra branch de destino: a que está mesclada não responde por ela.
fn names_another(text: &str, url: &str) -> bool {
    static NAMED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[!#](\d+)|\b(?:v\d[\d.]*|master|main|develop)\b").unwrap());
    let own = url.rsplit('/').next().unwrap_or_default();
    NAMED.captures_iter(text).any(|found| found.get(1).is_none_or(|number| number.as_str() != own))
}

/// A espera desta sessão é por algo de fora, que demora mesmo. O provedor manda; o texto só vale no que ele não diz.
/// `outdated`: ela escreveu antes da última resposta de uma filha.
fn waits_outside(stop: &Stop, outdated: bool) -> bool {
    match &stop.review {
        Review::Open | Review::Unread => true,
        Review::Blocked(_) => false,
        Review::Merged(url) => !outdated && says_it_waits(&stop.reply, names_another(&stop.reply, url)),
        Review::Unknown => !outdated && says_it_waits(&stop.reply, true),
    }
}

/// Um aviso por parada. Acordada depois dele por uma tarefa que deixou, ela pode ter voltado a esperar: aí cabe outro, só na
/// parada longa, para um vigia curto não virar laço de avisos.
fn already_told(own: &Stop, idle: f64) -> bool { own.told && !(own.woken && idle >= LONG) }

/// Ela se diz à espera pela marca. Sem a marca, só a parada longa conta: filha aberta e nada rodando já é espera, salvo se ela
/// depende do dono.
fn waits(reply: &str, idle: f64) -> bool { is_coord_only_reply(reply) || idle >= LONG && !needs_answer(reply) && !waits_for_owner(reply) }

/// "Aguardo a sua aprovação", "preciso que você": pedido ao dono sem pergunta nem `notify_owner`. "Não preciso de nada seu" não é, nem
/// "aguardo a aprovação", que nas conversas é quase sempre a do revisor do PR.
fn waits_for_owner(reply: &str) -> bool {
    static OWNER: LazyLock<Regex> = LazyLock::new(|| Regex::new(concat!(
        r"(?i)^(?P<before>.*?)\b(?:(?:aguard|esper|depend|falt|precis|wait|need)\w*\s+(?:(?:só|apenas|a|o|as|os|de|da|do|por|pela|pelo|for)\s+){0,3}",
        r"(?:seus?|suas?|você|ok|escolha|decis\w*|autoriza\w*|your?)|(?:precis|falt)\w*\s+que\s+você)\b")).unwrap());
    static NO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:não|nada|sem|nenhum\w*|no|not|nothing)\b").unwrap());
    // A negação só vale na mesma oração: "sem revisor no PR, preciso que você aprove" é pedido.
    let denied = |before: &str| before.rsplit(',').next().is_some_and(|clause| NO.is_match(clause));
    reply.split(['.', ';', '\n']).any(|part| OWNER.captures(part).is_some_and(|found| !denied(&found["before"])))
}

/// A mãe espera, ainda não foi avisada desta parada e nada de fora explica o silêncio. Passado o `LONG`, nem o que é de fora
/// explica: sem nada rodando, a notícia pode já ter saído e ninguém a traria.
fn stuck(own: &Stop, children: &[(&str, Stop)], idle: f64) -> bool {
    let outdated = children.iter().any(|(_, child)| child.at > own.at);
    waits(&own.reply, idle) && !already_told(own, idle)
        && (idle >= LONG || !waits_outside(own, outdated) && !children.iter().any(|(_, child)| waits_outside(child, false)))
}

/// Provado agora que nada roda na sessão; na dúvida, `false`.
async fn nothing_runs(st: &AppState, row: &SessionRow) -> bool { running(st, row).await == Some(false) }

/// Comando, subagente ou tarefa ainda rodando na sessão parada, pelo processo ou pelo motor; `None` = não dá para saber.
pub(super) async fn running(st: &AppState, row: &SessionRow) -> Option<bool> {
    if row.headless {
        // Só o motor do Claude diz o que segue em segundo plano.
        let Some(registry) = st.side.runtime.get().filter(|_| row.provider == "claude") else { return None };
        return registry.headless_quiet(&row.name).await.map(|quiet| !quiet);
    }
    // No Windows os comandos da sessão não são reconhecidos (`shells_of`), e tudo pareceria parado.
    if cfg!(windows) { return None; }
    let pid = st.list.discovered_agent_pids().await.ok().and_then(|pids| pids.get(&row.name).copied())?;
    tokio::task::spawn_blocking(move || {
        let procs = SystemProcs::default();
        let Ok(children) = procs.children(Duration::ZERO) else { return None };
        // O Claude pode se relançar como filho, e aí os comandos são filhos desse filho.
        let agent = crate::list::discover::reexec_leaf(&procs, i64::from(pid), &children);
        Some(!crate::state::shells::shells_of(agent, &procs).is_empty())
    }).await.ok().flatten()
}

fn notice(own: &Stop, children: &[(&str, Stop)], idle: f64) -> String {
    let minutes = (if idle >= LONG { LONG } else { STILL }) / 60.0;
    let lines: Vec<String> = children.iter().map(|(name, child)| {
        let reply = child.reply.split_whitespace().collect::<Vec<_>>().join(" ");
        let cut: String = reply.chars().take(REPLY_CHARS).collect();
        let (more, new) = (if cut.len() < reply.len() { "…" } else { "" }, if child.at > own.at { " (depois da sua última mensagem)" } else { "" });
        let blocked = match &child.review { Review::Blocked(why) => format!(" [{why}]"), _ => String::new() };
        format!("- {name}{new}:{blocked} {cut}{more}")
    }).collect();
    let own_review = match &own.review { Review::Blocked(why) => format!("A sua revisão {why}.\n"), _ => String::new() };
    format!("{PREFIX} Aviso automático do Hangar, não é mensagem do dono. Você ficou à espera, mas você e as suas filhas estão paradas há \
mais de {minutes} min, e o Hangar conferiu agora: nenhum subagente, comando ou processo em segundo plano roda em nenhuma delas.\n{own_review}\
Última resposta de cada filha:\n{}\n\
Confira o estado real em vez de responder de memória, siga o trabalho e feche a filha que não tem mais uso. Se ainda espera algo de \
fora (build, revisão, merge), deixe um comando em segundo plano que acabe junto com isso, para ele te acordar. Só se depender do dono, chame `notify_owner` com \
`kind: \"needs_you\"`. Se não restar nada a fazer ou a espera for legítima, responda só `[coord-interno]` e o motivo: este aviso não se repete nesta parada.", lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stop(at: f64, reply: &str) -> Stop { Stop { reply: reply.into(), at, ..Default::default() } }

    #[tokio::test]
    async fn an_unreadable_link_file_is_not_a_session_without_children() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = super::super::store::PairDir::new(tmp.path().to_path_buf(), tmp.path().join("archive"));
        let orq = crate::groups::orq::OrqVault::new().with_paths(tmp.path().to_path_buf(), tmp.path().to_path_buf());
        let groups = GroupService::new(dir, Arc::new(orq), String::new());
        assert_eq!(linked_to(Some(&groups), "mae").await, Some(Vec::new()), "sem arquivo não há ligada");
        std::fs::write(tmp.path().join("mae.json"), "{\"linked_children\": [\"lab::").unwrap();
        assert_eq!(linked_to(Some(&groups), "mae").await, None);
    }

    #[test]
    fn a_marked_wait_is_told_soon() {
        let done = || [("f", stop(20.0, "A área 1 está concluída, quatro PMs mescladas. Nada ficou pendente."))];
        assert!(stuck(&stop(10.0, "[coord-interno] A última está quase. Aguardo o merge e as builds."), &done(), STILL), "a filha já respondeu depois");
        assert!(!stuck(&stop(10.0, "Terminei. Quer que eu siga?"), &done(), LONG), "falou com o dono");
        assert!(!stuck(&Stop { told: true, ..stop(10.0, "[coord-interno] sigo esperando") }, &done(), LONG), "já avisada");
    }

    #[test]
    fn a_long_wait_is_told_even_without_the_mark() {
        let child = [("f", stop(20.0, "[coord-interno] O PR entrou. Aguardo o pacote."))];
        let own = |reply: &str| stop(10.0, reply);
        for reply in ["Só falta o PR da filha. Quando passar, eu fecho a sessão.", "A build da develop passou. Faltam as da v4024 e da master.",
            "Não preciso de nada seu; aviso quando o web ficar verde.", "Aguardo a filha terminar sua parte.", "Aguardo a aprovação para mesclar.",
            "Espero que a sua filha acabe a dela."] {
            assert!(stuck(&own(reply), &child, LONG), "{reply}");
            assert!(!stuck(&own(reply), &child, STILL), "{reply}");
        }
        assert!(stuck(&Stop { review: Review::Open, ..own("Aguardo a revisão.") }, &child, LONG), "a notícia de fora pode ter se perdido");
        for asks in ["As duas passaram.\n- **A) Mesclar**\n- **B) Esperar**", "Aguardo a sua aprovação para mesclar.", "O merge depende de você.",
            "Preciso que você aprove o merge.", "Sem revisor no PR, preciso que você aprove."] {
            assert!(!stuck(&own(asks), &child, LONG), "{asks}");
        }
        assert!(notice(&own("Falta a build."), &child, LONG).contains("30 min"));
    }

    #[test]
    fn a_grandchild_counts_as_a_child() {
        let row = |name: &str, by: Option<&str>| serde_json::from_value::<SessionRow>(json!({"name": name, "provider": "claude", "state": "idle", "linked_by": by})).unwrap();
        let rows = [row("a", None), row("neta", Some("f")), row("f", Some("a")), row("outra", Some("b")), row("b", None)];
        let names = |parent| descendants(&rows, parent).iter().map(|row| row.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("a"), ["f", "neta"]);
        assert_eq!(names("neta"), [""; 0]);
        let looped = [row("x", Some("y")), row("y", Some("x"))];
        assert_eq!(descendants(&looped, "x").len(), 1, "vínculo em círculo não prende a busca");
    }

    #[test]
    fn a_wait_for_a_review_is_left_alone_for_a_while() {
        let own = || stop(30.0, "[coord-interno] Aguardo a filha.");
        for reply in ["[coord-interno] Aguardo a revisão do MR !12", "Faltam as builds da master.", "Waiting for the PR review"] {
            assert!(!stuck(&own(), &[("f", stop(20.0, reply))], STILL), "{reply}");
            assert!(stuck(&own(), &[("f", stop(20.0, reply))], LONG), "{reply}");
        }
        assert!(!stuck(&stop(30.0, "[coord-interno] Espero o merge do PR"), &[("f", stop(20.0, "pronto"))], STILL));
        assert!(stuck(&own(), &[("f", stop(20.0, "O processo em segundo plano ainda não terminou."))], STILL), "o texto não prova processo");
    }

    #[test]
    fn the_provider_decides_before_the_text() {
        let own = stop(30.0, "[coord-interno] Aguardo a filha.");
        let child = |review, reply: &str| [("f", Stop { review, ..stop(20.0, reply) })];
        assert!(!stuck(&own, &child(review_from("open", Some("running"), Some(false), "u"), "pronto"), STILL), "a revisão está aberta");
        assert!(!stuck(&own, &child(Review::Unread, "pronto"), STILL), "sem leitura não há prova");
        assert!(stuck(&own, &child(review_from("merged", None, None, "u"), "Aguardo a revisão do MR"), STILL), "já mesclou");
        let merged = || Review::Merged("https://git.example/-/merge_requests/12".into());
        assert!(stuck(&own, &child(merged(), "Aguardo o merge do MR !12"), STILL), "é o que já entrou");
        for other in ["Aguardo as builds", "Aguardo o merge do MR !13", "Aguardo o MR da v4024"] {
            assert!(!stuck(&own, &child(merged(), other), STILL), "{other}");
        }
        for (pipeline, conflicts) in [(Some("failed"), None), (None, Some(true))] {
            let blocked = child(review_from("open", pipeline, conflicts, "https://git.example/1"), "Aguardo a revisão do MR");
            assert!(stuck(&own, &blocked, STILL));
            assert!(notice(&own, &blocked, STILL).contains("https://git.example/1"));
        }
    }

    #[test]
    fn a_stop_counts_as_told_until_someone_else_writes() {
        let ev = |kind, text: &str| (1.0, ChatEvent { kind, text: Some(text.into()), ..Default::default() });
        let mut events = vec![ev(ChatKind::UserMsg, "[painel: espera] Aviso"), ev(ChatKind::AssistantMsg, "[coord-interno] sigo")];
        assert!(stop_of(&events).unwrap().told);
        events.extend([ev(ChatKind::UserMsg, "The acme plugin sent a message: ok"), ev(ChatKind::AssistantMsg, "[coord-interno] certo")]);
        assert!(stop_of(&events).unwrap().told);
        let task = || (1.0, ChatEvent { kind: ChatKind::ToolResult, result: Some("task-notification".into()), ..Default::default() });
        let same_turn = [ev(ChatKind::UserMsg, "[painel: espera] Aviso"), ev(ChatKind::ToolUse, ""), ev(ChatKind::ToolResult, ""), task(), ev(ChatKind::AssistantMsg, "[coord-interno] parei a vigia")];
        assert!(already_told(&stop_of(&same_turn).unwrap(), LONG), "a tarefa acabou dentro do turno do aviso");
        let mut woken = events.clone();
        woken.extend([task(), ev(ChatKind::AssistantMsg, "[coord-interno] espero a próxima build")]);
        let after = stop_of(&woken).unwrap();
        assert!(after.told && after.woken && !already_told(&after, LONG) && already_told(&after, STILL), "a tarefa que ela deixou acabou: a espera é outra");
        events.extend([ev(ChatKind::UserMsg, "[de: f] [filha] feito"), ev(ChatKind::AssistantMsg, "[coord-interno] confiro")]);
        assert!(!stop_of(&events).unwrap().told);
        let night = hangar_night::answer("A");
        let answered = [ev(ChatKind::UserMsg, "[painel: espera] Aviso"), ev(ChatKind::AssistantMsg, "[coord-interno] A ou B?"), ev(ChatKind::UserMsg, &night), ev(ChatKind::AssistantMsg, "[coord-interno] feito")];
        assert!(!stop_of(&answered).unwrap().told, "a resposta do modo noite abre outra parada");
    }

    #[test]
    fn a_session_with_something_open_is_not_still() {
        let row = |extra: serde_json::Value| {
            let mut v = json!({"name": "a", "provider": "claude", "state": "idle", "last_reply_at": 1000.0});
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            serde_json::from_value::<SessionRow>(v).unwrap()
        };
        assert!(still(&row(json!({})), 1300.0));
        for extra in [json!({"state": "working"}), json!({"subagents_running": 1}), json!({"pending_questions": 1}), json!({"limited": true}), json!({"loop_status": "running"}), json!({"last_activity": 1200.0})] {
            assert!(!still(&row(extra.clone()), 1300.0), "{extra}");
        }
    }
}
