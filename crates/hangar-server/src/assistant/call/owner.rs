//! `zap_call_owner`: o Assistente liga para o dono pelo número de agente numa pendência urgente, com "Ligar quando
//! urgente" ligado. Uma ligação por pendência: a vaga fica no banco antes de tocar, e só volta quando o zap diz que a
//! ligação nem saiu.
use std::sync::Arc;

use chrono::Utc;
use hangar_assistant::OwnerCallGate;
use hangar_zap::{OwnerCall, ZapClient, ZapError};

use super::super::with_store;
use crate::routes::AppState;

/// Teto do motivo, que a voz diz ao atender.
const REASON_MAX: usize = 300;

/// Liga para o dono pela pendência `pending`. `Err` com o motivo para o modelo, sem ligar.
///
/// # Errors
///
/// A opção desligada, a pendência que não é urgente, não está aberta ou já teve ligação, e o zap que não ligou.
pub(crate) async fn call_owner(st: &Arc<AppState>, client: &ZapClient, pending: &str, reason: &str) -> Result<OwnerCall, String> {
    let reason = reason.trim();
    if reason.is_empty() || reason.chars().count() > REASON_MAX || reason.chars().any(char::is_control) {
        return Err(format!("zap_call_owner_invalid: reason é uma frase de até {REASON_MAX} caracteres"));
    }
    let (id, now) = (pending.to_owned(), Utc::now());
    let gate = with_store(st, move |store| store.reserve_owner_call(&id, now)).await
        .map_err(|error| format!("zap_call_owner_failed: {}", error.message))?;
    let refused = match gate {
        OwnerCallGate::Reserved => None,
        OwnerCallGate::Off => Some("zap_call_owner_off: o dono não ligou \"Ligar quando urgente\"; avise pelo assistant_post"),
        OwnerCallGate::Unknown => Some("zap_call_owner_unknown: o pending_id não é de uma pendência"),
        OwnerCallGate::NotUrgent => Some("zap_call_owner_not_urgent: só liga por pendência marcada urgent no assistant_pending_track"),
        OwnerCallGate::NotOpen => Some("zap_call_owner_closed: a pendência não está aberta"),
        OwnerCallGate::AlreadyCalled => Some("zap_call_owner_already_called: já houve uma ligação por esta pendência; não ligue de novo"),
    };
    if let Some(refused) = refused {
        return Err(refused.to_owned());
    }
    match client.call_owner(reason).await {
        Ok(call) => Ok(call),
        Err(error) if not_rung(&error) => {
            let id = pending.to_owned();
            if let Err(release) = with_store(st, move |store| store.release_owner_call(&id)).await {
                tracing::warn!(code = release.code, detail = ?release.detail, %pending, "vaga da ligação ao dono não voltou");
            }
            Err(format!("zap_call_owner_not_rung: a ligação não saiu ({error}); a pendência pode ligar numa próxima rodada"))
        }
        Err(error) => Err(format!("zap_call_owner_uncertain: a ligação pode ter tocado ({error}); não ligue de novo por esta pendência")),
    }
}

/// O zap recusou antes de tocar: fora do ar, sem a ponte de áudio (`agente_desconectado`), outra ligação em curso ou o
/// pedido inválido.
fn not_rung(error: &ZapError) -> bool {
    matches!(error, ZapError::Unavailable { .. }) || matches!(error.status(), Some(400 | 409 | 503))
}
