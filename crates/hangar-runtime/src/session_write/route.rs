//! Quem atende uma escrita: a porta da sessão, a entrada no registro e a decisão da tabela, nessa ordem. As rotas e a
//! resposta de cada caso ficam no servidor.
use std::time::Duration;

use super::table::{Owner, Provider, WriteRoute, decide};
use crate::runtime::gateway::{RuntimeRegistry, WriteTarget};
use crate::runtime::ingress::{GateClosed, IngressPass};

const UNHEALTHY_MSG: &str = "A sessão está com problema no Rust; tente de novo em instantes.";
pub const ROUTE_UNAVAILABLE: &str = "session_route_unavailable";
pub const PROVIDER_UNKNOWN: &str = "runtime_provider_unknown";

/// Entra na porta e SÓ ENTÃO procura a entrada; sem entrada o passe volta a sair (solto aqui).
pub async fn enter_then_find(runtime: &RuntimeRegistry, name: &str, wait: Duration) -> Result<Option<(IngressPass, WriteTarget)>, GateClosed> {
    let pass = runtime.ingress().enter(name, wait).await?;
    Ok(runtime.writable(name).await.map(|target| (pass, target)))
}

/// Quem atende uma escrita. `Failed`: a sessão é do Rust e não pôde ser atendida (entrada doente,
/// Codex com terminal que não deu para adotar); a escrita nunca cai no Python.
/// `Opening`: texto para o Codex com terminal que ainda abre a conversa, com a chave da fila dela.
/// `Asleep`: texto para a sessão adormecida (ou acordando), com a chave da fila dela.
/// `Unowned`: nenhum agente do Rust no nome (shell, Codex cru, nome inexistente); a resposta é do `unowned`.
pub enum Write { Rust(IngressPass, WriteTarget), Unowned, Busy, Opening(String), Asleep(String), Failed(crate::runtime::protocol::RuntimeError) }

/// Porta, entrada e tabela, nessa ordem. O passe só volta com `Rust`: repasse nunca o segura. Sem
/// entrada, o Codex com terminal do Rust é adotado na hora (`adopt_now`) e a entrada procurada de novo;
/// Codex com terminal ainda abrindo a conversa: texto vira `Opening`, o resto espera (`codex_terminal_starting`);
/// sem nada a adotar, `Unowned`.
pub async fn route_write(runtime: &RuntimeRegistry, name: &str, route: WriteRoute, wait: Duration) -> Write {
    use crate::runtime::protocol::RuntimeError;
    // O acordar fecha a porta: o texto que chega no meio dele vai à fila, sem esperar a vida nova.
    if route == WriteRoute::Input && let Some(key) = runtime.waking_key_for_text(name) { return Write::Asleep(key); }
    let (pass_in, mut target) = match enter_then_find(runtime, name, wait).await {
        Err(GateClosed) => return Write::Busy,
        Ok(Some(found)) => found,
        // Já foi para outra máquina: fila nova aqui ninguém levaria.
        Ok(None) => if let Some(target) = runtime.moved_to(name) {
            return Write::Failed(RuntimeError::new(crate::machine_move::guard::MOVED, &format!("a sessão foi para {target}; escreva lá")));
        // Parada para ir a outra máquina: o texto entra na fila dela e vai junto; o resto espera a mudança.
        } else if let Some(key) = runtime.moving_away(name) {
            return match key.filter(|_| route == WriteRoute::Input) {
                Some(key) => Write::Asleep(key),
                None => Write::Failed(crate::machine_move::guard::busy()),
            };
        } else { match runtime.adopt_now(name).await {
            None => return Write::Unowned,
            // Adormecida: o texto vai à fila da chave dela e o acordar já corre à parte; o resto espera.
            Some(Err(error)) if error.code == crate::runtime::gateway::ASLEEP_WAKING => {
                if route != WriteRoute::Input { return Write::Busy; }
                if let Some(key) = runtime.waking_key_for_text(name) { return Write::Asleep(key); }
                if let Some(mark) = runtime.asleep(name).await { return Write::Asleep(mark.key); }
                // O acordar acabou nesse meio-tempo: a vida nova recebe.
                match enter_then_find(runtime, name, wait).await {
                    Err(GateClosed) => return Write::Busy,
                    Ok(Some(found)) => found,
                    Ok(None) => return Write::Failed(error),
                }
            }
            Some(Err(error)) if error.code=="other_terminal_starting" && route==WriteRoute::Input=> {return match runtime.other_opening_key(name).await {Some(key)=>Write::Opening(key),None=>Write::Failed(error)};}
            Some(Err(error)) if error.code == crate::runtime::codex_relaunch::STARTING && route == WriteRoute::Input => {
                return match runtime.codex_opening(name).await {
                    Some(Ok(key)) => Write::Opening(key),
                    Some(Err(other)) => Write::Failed(other),
                    None => Write::Failed(error),
                };
            }
            Some(Err(error)) => return Write::Failed(error),
            Some(Ok(())) => match enter_then_find(runtime, name, wait).await {
                Err(GateClosed) => return Write::Busy,
                Ok(Some(found)) => found,
                Ok(None) => return Write::Failed(RuntimeError::new("codex_terminal_unadopted", "o Codex com terminal foi adotado e fechou em seguida")),
            },
        } },
    };
    let Some(provider) = Provider::from_str(&target.provider) else {
        return Write::Failed(RuntimeError::new(PROVIDER_UNKNOWN, "a sessão tem um agente que o servidor não conhece; nada foi enviado"));
    };
    if decide(route, provider, target.terminal) == Owner::Refused {
        return Write::Failed(RuntimeError::new(ROUTE_UNAVAILABLE, "esta ação não existe para este tipo de sessão; nada foi enviado"));
    }
    // Sem retrato no teto da escrita, o ator está preso: nada que espere a resposta dele passa adiante.
    let mut unanswered = false;
    if target.busy {
        let settled = runtime.settle_busy(name, &target).await;
        unanswered = settled.is_none();
        target.healthy = settled.unwrap_or(false);
    }
    // Exceção da entrada doente: o modo de permissão do Codex sem terminal cujo processo caiu e não voltou
    // é lido e gravado no arquivo da sessão, e vale na próxima subida (como no Python).
    if !target.healthy && route == WriteRoute::CodexPermission && dead_headless_codex(&target).await { return Write::Rust(pass_in, target); }
    // Tirar, editar e mover na fila sem terminal mexem só na fila do ator, que atende com o agente fora do ar:
    // sem isto, a mensagem de uma sessão que não consegue reabrir não sai da fila. Sem pedir a reabertura aqui:
    // ela pararia o ator e cancelaria a ação já admitida; os outros caminhos de escrita e o SSE a pedem. Só com o
    // ator respondendo: preso, a ação ficaria esperando sem prazo.
    if !target.healthy && !target.terminal && !unanswered && route.queue_only() && actor_answers(&target).await {
        return Write::Rust(pass_in, target);
    }
    if !target.healthy {
        // O 503 fica; a reabertura que o Python fazia antes de entregar é pedida agora.
        runtime.request_reopen(name);
        return Write::Failed(RuntimeError::new("runtime_unhealthy", UNHEALTHY_MSG));
    }
    Write::Rust(pass_in, target)
}

/// O ator devolve o retrato: vivo, mesmo com o agente fora do ar. Encerrado, a escrita vai ao 503 com reabertura.
async fn actor_answers(target: &WriteTarget) -> bool {
    matches!(tokio::time::timeout(std::time::Duration::from_secs(1), target.handle.snapshot()).await, Ok(Ok(_)))
}

async fn dead_headless_codex(target: &WriteTarget) -> bool {
    target.provider == "codex" && !target.terminal && target.handle.view().await.is_ok_and(|view| view["alive"] == false)
}
