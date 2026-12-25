//! Rota `GET`/`PUT /api/coordination/beta` para o interruptor Beta "Nova coordenação".
//! Lê e grava `~/.hangar/coordination-beta.json` via `hangar-delegation::coord_beta`, sem tocar no
//! `session-options.json` (mantém compatibilidade de rollback com servidores antigos).
use crate::{
    groups::{link_return, link_state},
    routes::{AppState, gate},
    session_write::{detail_body, json_response},
};
use axum::{
    body::to_bytes,
    extract::{ConnectInfo, Request, State},
    http::{Method, StatusCode},
    response::Response,
};
use hangar_api::session::SessionRow;
use serde::Deserialize;
use serde_json::json;
use std::{
    net::SocketAddr,
    sync::{Arc, atomic::Ordering},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Save {
    enabled: bool,
}

/// Estado efetivo em memória do Beta "Nova coordenação" nesta máquina (`false` por padrão).
pub(crate) fn enabled(st: &AppState) -> bool {
    st.coordination_beta.load(Ordering::Relaxed)
}

pub(crate) fn set_enabled(st: &AppState, value: bool) {
    st.coordination_beta.store(value, Ordering::Relaxed);
}

/// O que a coordenadora recebe sozinha da filha ligada. O resto (queda, travada, limite, cofre) ela não recebe, e a filha avisa o dono.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChildNotice {
    /// Pergunta ou pedido de permissão aberto, ou resposta que termina em opções com letras.
    Question,
    /// Fim do trabalho: a resposta final.
    Ending,
}

/// Com a Nova coordenação, quem fala com o dono é a coordenadora, desde que o aviso chegue a ela. Na dúvida, a filha avisa.
pub(crate) async fn speaks_through_parent(st: &AppState, session: &str, notice: ChildNotice) -> bool {
    if !enabled(st) { return false; }
    let row = match st.list.find_row(session).await {
        Ok(Some(row)) => row,
        Ok(None) => return false,
        Err(error) => return unreadable(st, session, error.code),
    };
    let Some(parent) = returning_parent(&row).map(str::to_owned) else { return false };
    let (server, dir) = (st.current_server_id(), st.hangar_dir.clone());
    // Opções com letras são a resposta final do turno, e voltam como ela.
    let question = notice == ChildNotice::Question && !crate::list::reply::awaits_letters(&row);
    let speaks = tokio::task::spawn_blocking(move || {
        // Sem o registro da ligação, o retorno também não entrega.
        let Some(link) = link_state::read(&dir)?.remove(&row.name) else { return Ok(false) };
        if question { return Ok(!hangar_group_store::is_remote(&parent)); }
        if before_recovery(&link, row.last_reply_at) { return Ok(false); }
        link_return::followed_turn(&row, &parent, &server, !link.adopted, true, link.returned_partial).map(returns)
    }).await;
    match speaks {
        Ok(Ok(speaks)) => speaks,
        Ok(Err(error)) => unreadable(st, session, &format!("{:?}", error.kind())),
        Err(_) => unreadable(st, session, "join"),
    }
}

/// O registro refeito não sabe quando a ligação nasceu, e o retorno só entrega resposta posterior a ele.
fn before_recovery(link: &link_state::LinkReturn, last_reply_at: Option<f64>) -> bool {
    link.recovered && last_reply_at.is_none_or(|at| at <= link.linked_at)
}

/// Só o turno pedido pela coordenadora volta a ela. O de uma pessoa, de outra sessão ou sem pedido achado, não.
fn returns(turn: link_return::FollowedTurn) -> bool {
    use link_return::FollowedTurn::{Answered, Failed, NotAsked, Unfinished, Unknown};
    match turn {
        Answered | Unfinished | Failed => true,
        NotAsked | Unknown => false,
    }
}

fn unreadable(st: &AppState, session: &str, error: &str) -> bool {
    tracing::warn!(code = "push_parent_unreadable", error, "vínculo ou turno da filha ilegível");
    st.diag.report("rust.push_gate_failed", session, "push_parent_unreadable", "vínculo ou turno da filha ilegível; o aviso saiu");
    false
}

/// A coordenadora a quem a resposta desta filha volta sozinha; Pi, omp e Kimi não têm esse retorno.
fn returning_parent(row: &SessionRow) -> Option<&str> {
    row.linked_by.as_deref().filter(|parent| !parent.is_empty() && link_return::returnable(&row.provider))
}

fn guest_reads(request: &Request) -> bool {
    request.method() == Method::GET && crate::login_guests::gate::login(request).is_some()
}

fn failure(status: StatusCode, code: &str, message: &str) -> Response {
    json_response(status, detail_body(code, message, json!({})))
}

/// `GET`/`PUT /api/coordination/beta`: gravar é só do dono; convidado com login lê.
pub async fn handle(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let is_owner = match gate(&state, peer, &request).await {
        Ok((_, owner)) => owner,
        Err(error) => return crate::auth::unavailable(error),
    };
    if !is_owner && !guest_reads(&request) {
        return crate::session_write::not_owner(&state, peer, request).await;
    }
    let save = if request.method() == Method::PUT {
        match to_bytes(request.into_body(), 4 * 1024)
            .await
            .ok()
            .and_then(|raw| serde_json::from_slice::<Save>(&raw).ok())
        {
            Some(save) => Some(save.enabled),
            None => {
                return failure(
                    StatusCode::BAD_REQUEST,
                    "coordination_beta_invalid",
                    "opção da Nova coordenação inválida",
                );
            }
        }
    } else {
        None
    };
    let home = state.accounts.env.home.clone();
    let result = tokio::task::spawn_blocking(move || match save {
        Some(value) => hangar_delegation::coord_beta::write(&home, value),
        None => hangar_delegation::coord_beta::read(&home)
            .map(|cfg| cfg.unwrap_or_default()),
    })
    .await;
    match result {
        Ok(Ok(config)) => {
            set_enabled(&state, config.enabled);
            json_response(StatusCode::OK, json!(config))
        }
        Ok(Err(error)) => {
            tracing::warn!(code = "coordination_beta_unavailable", %error, "falha ao ler/gravar coordination-beta.json");
            failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "coordination_beta_unavailable",
                "não foi possível ler ou guardar a opção da Nova coordenação",
            )
        }
        Err(error) => {
            tracing::warn!(code = "coordination_beta_join_failed", %error, "tarefa de coordination-beta interrompida");
            failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "coordination_beta_unavailable",
                "não foi possível ler ou guardar a opção da Nova coordenação",
            )
        }
    }
}

#[cfg(test)]
mod parent_tests {
    use super::{before_recovery, link_return::FollowedTurn, link_state::LinkReturn, returning_parent, returns};
    use hangar_api::session::SessionRow;
    use serde_json::json;

    #[test]
    fn only_a_linked_child_whose_answer_returns_has_a_parent_to_speak() {
        let row = |provider: &str, parent: Option<&str>| -> SessionRow {
            serde_json::from_value(json!({"name": "filha", "provider": provider, "linked_by": parent})).unwrap()
        };
        assert_eq!(returning_parent(&row("claude", Some("mae"))), Some("mae"));
        assert_eq!(returning_parent(&row("pi", Some("mae"))), None, "a resposta do Pi não volta sozinha");
        assert_eq!(returning_parent(&row("claude", None)), None, "sessão sem coordenadora avisa");
    }

    #[test]
    fn only_a_turn_the_coordinator_asked_for_stays_quiet() {
        assert!(returns(FollowedTurn::Answered) && returns(FollowedTurn::Unfinished) && returns(FollowedTurn::Failed));
        assert!(!returns(FollowedTurn::NotAsked), "pedido digitado na filha");
        assert!(!returns(FollowedTurn::Unknown), "recado de outra sessão");
    }

    #[test]
    fn an_answer_older_than_the_recovered_link_never_reaches_the_coordinator() {
        let link = |recovered| LinkReturn { linked_at: 100.0, recovered, ..LinkReturn::default() };
        assert!(before_recovery(&link(true), Some(100.0)) && before_recovery(&link(true), None));
        assert!(!before_recovery(&link(true), Some(101.0)));
        assert!(!before_recovery(&link(false), Some(50.0)), "a abertura pode responder antes da ligação");
    }
}
