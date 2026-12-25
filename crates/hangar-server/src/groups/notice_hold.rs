//! Recado que não pede ação não acorda a sessão: fica com os recados guardados (`child_hold`), aparece na conversa na hora em
//! que chega e vai junto da próxima mensagem que abrir um turno. Quem espera justamente por ele não dorme para sempre:
//! passado `MAX_HELD`, os guardados abrem um turno, todos juntos.
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use axum::http::StatusCode;
use hangar_api::session::SessionRow;
use hangar_delegation::coord_marker::{parse_group_header, parse_peer_header};
use serde_json::{Value, json};

use super::child_hold::{self, Held};
use super::link_state::blocking;
use crate::routes::AppState;
use crate::state::monitor::wall_now;

/// Quanto um aviso espera sozinho, em segundos.
pub(super) const MAX_HELD: f64 = 900.0;
/// A resposta que chega à mãe até isto depois de um recado da própria filha, sem nada novo para ela no meio, conta o mesmo.
const REPEAT: f64 = 120.0;
/// Os apps levam `[painel: …]` à aba Avisos; o `link_return` não toma este turno por pedido de alguém.
pub(crate) const PREFIX: &str = "[painel: avisos guardados]";

/// O último recado que cada sessão recebeu por fora (`None`) e de cada remetente, na hora do servidor. Some no reinício:
/// sem ele, a resposta acorda a mãe, como antes.
static HEARD: LazyLock<Mutex<HashMap<(String, Option<String>), f64>>> = LazyLock::new(Default::default);

/// Texto que uma sessão ou pessoa mandou pela rota. Retorno automático e pergunta repassada não passam aqui.
pub(crate) fn heard(name: &str, text: &str) {
    let now = wall_now();
    let mut heard = HEARD.lock().unwrap_or_else(PoisonError::into_inner);
    heard.retain(|_, at| now - *at < REPEAT);
    heard.insert((name.to_owned(), None), now);
    if let Some((sender, _)) = parse_peer_header(text) { heard.insert((name.to_owned(), Some(sender.to_owned())), now); }
}

/// A filha acabou de contar isto à mãe por recado, e nada chegou a ela depois.
fn repeats(heard: &HashMap<(String, Option<String>), f64>, parent: &str, child: &str, now: f64) -> bool {
    let Some(told) = heard.get(&(parent.to_owned(), Some(child.to_owned()))).filter(|at| now - **at < REPEAT) else { return false };
    heard.get(&(child.to_owned(), None)).is_none_or(|asked| asked < told)
}

/// Termina em pergunta ou diz que travou: quem recebe tem o que fazer.
pub(super) fn needs_answer(text: &str) -> bool {
    static STUCK: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(
        r"(?i)\b(não consegui|bloquead[oa]s?|travad[oa]s?|impedid[oa]s?|sem acesso|blocked|stuck)\b").unwrap());
    let last = text.trim_end().rsplit('\n').next().unwrap_or_default().trim_end_matches(['*', '_', '`', '"', ')', ' ']);
    last.ends_with('?') || STUCK.is_match(text) || !hangar_api::lettered::parse(text).is_empty()
}

/// O marco de grupo que conta uma falha. Só nele: no retorno da filha, "0 falharam" é o resultado dos testes.
fn tells_failure(text: &str) -> bool {
    static FAILED: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(
        r"(?i)\b(falhou|falharam|quebrou|quebrad[oa]s?|vermelh[oa]s?|urgente|failed|broken)\b").unwrap());
    FAILED.is_match(text)
}

/// Aviso por escolha de quem manda (`declared`), marco de grupo (`[grupo: …]`) ou resposta que repete o recado recém-mandado.
fn is_notice(name: &str, text: &str, automatic: bool, declared: bool) -> bool {
    if declared { return true; }
    if needs_answer(text) { return false; }
    if parse_group_header(text).is_some() { return !tells_failure(text); }
    automatic && parse_peer_header(text).is_some_and(|(child, _)|
        repeats(&HEARD.lock().unwrap_or_else(PoisonError::into_inner), name, child, wall_now()))
}

/// Guarda o aviso e o mostra na conversa; `None` = não é aviso, ou não deu para guardar e mostrar: segue o caminho comum.
pub(crate) async fn hold(st: &AppState, name: &str, text: &str, automatic: bool, counted: bool, declared: bool) -> Option<((StatusCode, Value), String)> {
    if text.trim_start().starts_with('/') || !is_notice(name, text, automatic, declared) { return None; }
    let Ok(Ok(Some(row))) = tokio::time::timeout(crate::locate::LOCATE_TIMEOUT, st.list.find_row(name)).await else { return None };
    // Na orquestração cada papel anda pelo recado que recebe.
    if row.provider == "orq" || row.pair_gid.as_ref().is_some_and(|gid| crate::list::reply::current_orq_groups(st).contains(gid)) { return None; }
    let held = Held::notice(text, automatic, counted, &row, wall_now());
    let (dir, to, id) = (st.hangar_dir.clone(), name.to_owned(), held.id.clone());
    if let Err(error) = blocking(move || child_hold::keep(&dir, &to, held)).await {
        child_hold::failed(st, name, "notice_hold_store_failed", "o aviso não pôde ser guardado e entrou na hora", &child_hold::kind(&error));
        return None;
    }
    // Sem a nota o dono não veria o aviso: ele volta ao caminho comum.
    let note = format!("notice-{id}");
    let meta = json!({"kind": crate::transcript::history::HELD_NOTICE});
    if let Err(code) = crate::notice_actions::note(st, name, &note, &format!("note:{id}"), text, meta).await {
        child_hold::failed(st, name, &code, "o aviso guardado não apareceu na conversa e entrou na hora", "");
        // Já foi junto de outra mensagem: entregar de novo o daria em dobro.
        if !matches!(child_hold::cancel(st, name, &id).await, Ok(true)) { return Some((answer(), id)); }
        return None;
    }
    Some((answer(), id))
}

fn answer() -> (StatusCode, Value) {
    (StatusCode::OK, json!({"ok": true, "delivered": false, "steered": false, "native": false, "held": true, "notice": true}))
}

/// Os avisos que foram no fim de uma mensagem ainda sem resposta do envio.
pub(crate) struct Carried(Vec<String>);

/// Junta à mensagem os avisos guardados da sessão. Comando de barra e de shell (`!`) não levam nada.
pub(crate) async fn attach(st: &AppState, name: &str, text: &str) -> (String, Option<Carried>) {
    let alone = || (text.to_owned(), None);
    if text.trim().is_empty() || text.trim_start().starts_with(['/', '!']) || !hangar_core::handoff::trailing_notices(text).is_empty() { return alone(); }
    let (dir, to) = (st.hangar_dir.clone(), name.to_owned());
    match blocking(move || child_hold::take_notices(&dir, &to)).await {
        Ok(held) if held.is_empty() => alone(),
        Ok(held) => {
            let lines: Vec<String> = held.iter().map(|item| format!("[{}] {}", clock(item.at), item.text)).collect();
            (format!("{text}{}", hangar_core::handoff::notices_block(&lines)), Some(Carried(held.into_iter().map(|item| item.id).collect())))
        }
        Err(error) => {
            child_hold::failed(st, name, "child_hold_unreadable", "avisos guardados ilegíveis; a mensagem foi sem eles", &child_hold::kind(&error));
            alone()
        }
    }
}

fn clock(at: f64) -> String {
    chrono::DateTime::from_timestamp(at as i64, 0).map_or_else(String::new, |at| at.with_timezone(&chrono::Local).format("%d/%m %H:%M").to_string())
}

/// `sent`: a mensagem entrou, ou pode ter entrado. Recusada, os avisos voltam a esperar.
pub(crate) async fn settle(st: &AppState, name: &str, carried: Option<Carried>, sent: bool) {
    let Some(Carried(ids)) = carried else { return };
    let dir = st.hangar_dir.clone();
    if let Err(error) = blocking(move || child_hold::settle_notices(&dir, &ids, sent)).await {
        child_hold::failed(st, name, "child_hold_store_failed", "avisos entregues não saíram do arquivo e podem repetir", &child_hold::kind(&error));
    }
}

/// Por que os avisos saem sem esperar outra mensagem.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Flush { Working, Overdue }

/// `turn`: há um turno aberto que aceita mensagem no meio.
pub(super) fn flush_for(notices: &[Held], turn: bool, now: f64) -> Option<Flush> {
    let oldest = notices.iter().filter(|item| !item.leaving).map(|item| item.at).min_by(f64::total_cmp)?;
    if turn { return Some(Flush::Working); }
    (now - oldest >= MAX_HELD).then_some(Flush::Overdue)
}

/// Turno aberto agora, no Claude e no Codex: nos outros a mensagem esperaria na fila e abriria outro turno. A linha da lista
/// não serve: com subagente em segundo plano ela diz `working` sem turno nenhum.
pub(super) async fn in_turn(st: &AppState, row: &SessionRow) -> bool {
    if !matches!(row.provider.as_str(), "claude" | "codex") { return false; }
    let Some(runtime) = st.state.runtime.get() else { return false };
    let Some(target) = runtime.writable(&row.name).await else { return false };
    tokio::time::timeout(Duration::from_secs(1), target.handle.snapshot()).await.ok().and_then(Result::ok)
        .is_some_and(|snapshot| crate::runtime::protocol::turn_marker(&snapshot["view"]).is_some())
}

/// Entrega os guardados numa mensagem só; `false` = não entrou, e a próxima volta tenta de novo.
pub(super) async fn flush(st: &AppState, name: &str, why: Flush) -> bool {
    let text = match why {
        Flush::Working => format!("{PREFIX} Chegaram durante o trabalho. Siga com o que está fazendo."),
        Flush::Overdue => format!("{PREFIX} Nada mais chegou em {} min. Se você esperava por algum deles, siga o trabalho; senão, encerre em uma linha.",
            (MAX_HELD / 60.0) as u32),
    };
    let (text, carried) = attach(st, name, &text).await;
    if carried.is_none() { return true; }
    let message = crate::session_write::message_source::MessageContext::automation(st, false);
    let (status, answer) = message.scope(crate::session_write::input::deliver_held(st, name, &text, false, &crate::mods::state::random_hex(16))).await;
    let sent = status.is_success() || answer["uncertain"] == true;
    settle(st, name, carried, sent).await;
    if !sent { child_hold::failed(st, name, answer["detail"]["code"].as_str().unwrap_or("child_hold_refused"), "avisos guardados ainda não entraram", status.as_str()); }
    sent
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(entries: &[(&str, Option<&str>, f64)]) -> HashMap<(String, Option<String>), f64> {
        entries.iter().map(|(to, from, at)| (((*to).to_owned(), from.map(str::to_owned)), *at)).collect()
    }

    #[test]
    fn the_return_right_after_the_childs_own_message_is_a_repeat() {
        let told = at(&[("mae", Some("filha"), 100.0), ("mae", None, 100.0)]);
        assert!(repeats(&told, "mae", "filha", 150.0));
        assert!(!repeats(&told, "mae", "outra", 150.0));
        assert!(!repeats(&told, "mae", "filha", 100.0 + REPEAT), "passou tempo: pode ser outro resultado");
        let answered = at(&[("mae", Some("filha"), 100.0), ("filha", None, 110.0)]);
        assert!(!repeats(&answered, "mae", "filha", 150.0), "a mãe respondeu no meio: a resposta é nova");
        let before = at(&[("mae", Some("filha"), 100.0), ("filha", None, 90.0)]);
        assert!(repeats(&before, "mae", "filha", 150.0));
    }

    #[test]
    fn only_messages_that_ask_nothing_are_notices() {
        for (text, automatic, declared, notice) in [
            ("[grupo: api] terminei minha parte", false, false, true),
            ("[grupo: vps::api] contrato atualizado", false, false, true),
            ("[grupo: api] alguém sabe a porta do proxy?", false, false, false),
            ("[grupo: api] a develop quebrou no meu merge", false, false, false),
            ("[de: api] build verde", false, true, true),
            ("[de: api] qual porta você usa", false, false, false),
            ("[de: filha-sem-recado] [filha] pronto", true, false, false),
            ("[painel: vigia PM-1] a sessão está ociosa", false, false, false),
            ("[de fora: ana] faz o deploy", false, false, false),
            ("pode seguir", false, false, false),
        ] { assert_eq!(is_notice("mae-regra", text, automatic, declared), notice, "{text}"); }
    }

    #[test]
    fn a_question_or_a_block_always_wakes() {
        heard("mae-pergunta", "[de: filha] PRONTO relatorio.md");
        assert!(is_notice("mae-pergunta", "[de: filha] [filha] Mandei o relatório.", true, false));
        for text in ["[de: filha] [filha] Feito.\n\nPosso publicar?", "[de: filha] [filha] Feito. **Posso publicar?**",
            "[de: filha] [filha] Estou bloqueada: falta a senha."] {
            assert!(!is_notice("mae-pergunta", text, true, false), "{text}");
        }
    }

    #[test]
    fn held_notices_leave_in_a_turn_or_at_the_deadline() {
        let row: SessionRow = serde_json::from_value(json!({"name": "mae", "provider": "claude", "state": "idle"})).unwrap();
        let item = |at: f64| Held::notice("[grupo: api] x", false, false, &row, at);
        let held = [item(100.0), item(500.0)];
        assert_eq!(flush_for(&held, false, 600.0), None, "parada, espera a próxima mensagem");
        assert_eq!(flush_for(&held, true, 600.0), Some(Flush::Working));
        assert_eq!(flush_for(&held, false, 100.0 + MAX_HELD), Some(Flush::Overdue), "o prazo é o do mais antigo");
        assert_eq!(flush_for(&[], true, 600.0), None);
    }
}
