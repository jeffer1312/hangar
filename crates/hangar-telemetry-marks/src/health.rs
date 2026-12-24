//! As falhas de saúde que o servidor percebe sozinho, gravadas no diário da telemetria.
use hangar_telemetry::Telemetry;
use hangar_usage_diary::Severity;

use super::{Facts, host, installed};

/// Registra uma falha que o servidor percebeu sozinho (`events::HEALTH`), com a causa fechada e o
/// retrato da máquina (e da sessão `session`, quando é de uma). `extra` leva chaves de `events::CONTEXT`
/// próprias da falha; `at` é quando ela aconteceu, se não foi agora. Sem coleta ligada não grava nada.
/// Quem chama já limita a repetição (uma vez por minuto por sessão e código, como o log).
pub fn report_health(code: &'static str, cause: &str, severity: Severity, session: Option<&str>,
                     extra: Facts, at: Option<chrono::DateTime<chrono::FixedOffset>>) {
    let Some(write) = health_write(code, cause, severity, session, extra, at) else { return };
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            // O retrato da máquina lê memória e discos: fora da thread do runtime, junto da gravação.
            let task = handle.spawn_blocking(move || { write(); });
            // Pânico ao ler o retrato ou gravar não some calado: vai ao diário como a tarefa da telemetria que caiu.
            handle.spawn(async move { if task.await.is_err() && let Some(host) = host() { host.task_failed(); } });
        }
        Err(_) => { write(); }
    }
}

/// Grava a falha aqui mesmo, sem a sessão, e diz se gravou: para quem só dá o aviso por dado com a gravação feita.
/// Bloqueante.
pub fn record_health_now(code: &'static str, cause: &str, severity: Severity, extra: Facts) -> bool {
    health_write(code, cause, severity, None, extra, None).is_some_and(|write| write())
}

/// O registro de saúde pronto para gravar, que diz se gravou; `None` sem coleta ligada.
fn health_write(code: &'static str, cause: &str, severity: Severity, session: Option<&str>,
                extra: Facts, at: Option<chrono::DateTime<chrono::FixedOffset>>) -> Option<impl FnOnce() -> bool + Send + 'static> {
    let Some(health) = hangar_telemetry::events::HEALTH.iter().find(|h| h.code == code) else {
        debug_assert!(false, "código de saúde fora de events::HEALTH: {code}");
        return None;
    };
    let period = installed().and_then(Telemetry::collection)?;
    let host = host()?;
    let base = host.diary_base()?;
    // A falha de uma vida anterior (`at`) vai no lote do binário dela e sem o retrato de agora, que seria de outra máquina.
    let previous = at.is_some();
    let build = installed().filter(|_| previous).map(|t| t.previous_build().to_owned());
    let (event, cause, session) = (health.event, cause.to_owned(), session.map(str::to_owned));
    let now = chrono::Local::now().fixed_offset();
    // A sessão é lida agora, como em `record_action`: na vez da gravação ela já pode estar noutro estado, ou ser outra.
    let session = session.map(|name| host.session_facts(&name)).unwrap_or_default();
    Some(move || {
        let mut ctx = if previous { Vec::new() } else { host.machine_facts() };
        ctx.extend(session);
        ctx.extend(extra);
        match hangar_usage_diary::record_health(&base, &period.id, now, at, event, code, &cause, severity, &ctx, build.as_deref()) {
            Ok(_) => true,
            Err(error) => {
                // O alvo é o de antes da mudança de crate: ele vai na telemetria como o módulo do aviso.
                tracing::warn!(target: "hangar_server::telemetry_hooks", code = "telemetry_diary_write_failed", ?error, "falha ao gravar saúde no diário da telemetria");
                false
            }
        }
    })
}
