//! O zap do Assistente no servidor: o `ZapManager` com a pergunta de se o Assistente é desta máquina e, sem
//! pedido, 2 min depois da subida e de hora em hora, a troca do programa pela release nova sob os mesmos portões
//! do hcu. A tag que já falhou depois de começar a troca não é tentada de novo sozinha.
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use hangar_api::assistant::Settings;
use hangar_zap::ZapManager;
use hangar_zap::install::{AutoUpdate, Context, Outcome};
use serde_json::{Value, json};

use crate::assistant::enable::{Machine, Probe};
use crate::routes::AppState;
use crate::update::auto_gate::{Gate, clock, policy};

/// Fora da subida: a troca religa o serviço, e a subida já tem o que fazer.
const FIRST_WAIT: Duration = Duration::from_secs(120);
/// Quanto vale a última resposta de onde está o Assistente: a tela relê o estado do zap a toda hora, e cada resposta
/// nova pergunta a todos os peers.
const HERE_FOR: Duration = Duration::from_secs(30);
const GATE: Gate = Gate {
    event: "zap.atualizar",
    config_failed: "zap_update_config_failed",
    panicked: "zap_update_task_panicked",
    what: "zap",
};

/// O zap do servidor, criado no primeiro uso, com os dados na pasta do Hangar que o ouvinte do Assistente lê.
pub(crate) fn manager(st: &Arc<AppState>) -> Arc<ZapManager> {
    st.zap.get_or_init(|| {
        let mut ctx = Context::new(&st.accounts.env.home);
        ctx.paths.data = crate::assistant::zap::data_dir(&st.hangar_dir);
        ctx.paths.service = st.hangar_dir.join("zap-service");
        let weak = Arc::downgrade(st);
        let last: Arc<Mutex<Option<(Instant, bool)>>> = Arc::default();
        ZapManager::with_context(ctx, Arc::new(move || {
            let (weak, last) = (weak.clone(), last.clone());
            Box::pin(async move {
                if let Some((at, here)) = *last.lock().unwrap_or_else(PoisonError::into_inner) && at.elapsed() < HERE_FOR {
                    return here;
                }
                let Some(st) = weak.upgrade() else { return false };
                let here = assistant_here(&st).await;
                *last.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), here));
                here
            })
        }))
    }).clone()
}

/// `hangar_assistant::assistant_here` com a configuração daqui e o `GET /api/assistant` dos peers; o peer que não
/// responde fica de fora, como na conferência das máquinas. A configuração ilegível conta como fora daqui.
pub(crate) async fn assistant_here(st: &Arc<AppState>) -> bool {
    let settings = match crate::assistant::with_store(st, |store| store.settings()).await {
        Ok(settings) => settings,
        Err(error) => {
            tracing::warn!(code = error.code, "zap: configuração do Assistente ilegível; tratado como fora desta máquina");
            return false;
        }
    };
    let peers: Vec<(Settings, String)> = Machine { st: st.clone() }.peers().await.into_iter()
        .filter_map(|(peer, answer)| answer.ok().map(|status| {
            let machine = if status.machine.is_empty() { peer } else { status.machine };
            (status.settings, machine)
        }))
        .collect();
    hangar_assistant::assistant_here(&settings, &crate::dream::this_machine(&st.memory_state()), &peers)
}

/// Só a subida liga; nunca segura a subida.
pub(crate) fn spawn(state: Arc<AppState>) {
    tokio::spawn(async move {
        let diary = crate::diag::diary_dir_in(&state.accounts.env);
        clock(diary.clone(), &GATE, GATE.event, FIRST_WAIT, || pass(state.clone(), diary.clone())).await;
    });
}

/// Sem zap instalado nem lê os portões: a configuração ilegível não vai ao diário a cada hora por ele.
async fn pass(state: Arc<AppState>, diary: Option<PathBuf>) {
    let zap = manager(&state);
    if hangar_zap::install::current(&zap.context().paths).is_none() || !policy(&state, &GATE, diary.as_deref()).allows_update() {
        return;
    }
    record(diary.as_deref(), zap.auto_update().await.as_ref());
}

/// `None`: outra tarefa do zap com a vez; a próxima hora tenta de novo.
fn record(diary: Option<&Path>, update: Option<&AutoUpdate>) {
    let Some(AutoUpdate { from, to, result }) = update else { return };
    match result {
        Ok(Outcome::Updated) => tracing::info!(from = %from, to = %to, "zap: atualizado de {from} para {to}"),
        Ok(outcome) => tracing::debug!(outcome = ?outcome, from = %from, to = %to, "zap: atualização automática sem troca"),
        Err(failure) => tracing::warn!(code = failure.code, from = %from, to = %to, "zap: a atualização automática falhou"),
    }
    if let Some(line) = diary_line(update) {
        crate::diag::record_blocking(diary, &[line], GATE.what);
    }
}

/// O diário leva só o código: o detalhe pode trazer a saída do programa.
fn diary_line(update: Option<&AutoUpdate>) -> Option<Value> {
    let AutoUpdate { from, to, result } = update?;
    match result {
        Ok(Outcome::Updated) => Some(json!({"evento": "zap.atualizado", "nivel": "info", "de": from, "para": to})),
        Ok(_) => None,
        Err(failure) => Some(json!({"evento": GATE.event, "nivel": "erro", "codigo": failure.code, "de": from, "para": to})),
    }
}

#[cfg(test)]
mod tests {
    use hangar_zap::install::Failure;

    use super::*;

    fn update(result: Result<Outcome, Failure>) -> AutoUpdate {
        AutoUpdate { from: "v0.3.0".into(), to: "v0.3.1".into(), result }
    }

    #[test]
    fn a_swap_and_a_failure_go_to_the_diary_and_nothing_else_does() {
        assert_eq!(diary_line(None), None, "outra tarefa com a vez");
        assert_eq!(diary_line(Some(&update(Ok(Outcome::Updated)))),
            Some(json!({"evento": "zap.atualizado", "nivel": "info", "de": "v0.3.0", "para": "v0.3.1"})));
        let failed = update(Err(Failure::new("zap_update_rolled_back", "saída do programa")));
        assert_eq!(diary_line(Some(&failed)), Some(json!({"evento": "zap.atualizar", "nivel": "erro",
            "codigo": "zap_update_rolled_back", "de": "v0.3.0", "para": "v0.3.1"})));
        for outcome in [Outcome::AlreadyLatest, Outcome::Skipped] {
            assert_eq!(diary_line(Some(&update(Ok(outcome)))), None, "{outcome:?}");
        }
    }
}
