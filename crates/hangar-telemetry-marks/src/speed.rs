//! O relógio de velocidade: da abertura e da mensagem do dono até pronta, entregue e respondida.
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use hangar_core::clock::wall_now;
use hangar_delegation::coord_marker::RELAY;
use hangar_telemetry::events::{OpenStep, OpenedBy, Provider, Surface};
use hangar_telemetry::speed::{Measure, Profile, Session, SpeedClock};

use super::{installed, with_pressure};

/// O relógio e a época de consentimento em que ele começou: aceite novo zera o que ficou pendente.
static SPEED: LazyLock<Mutex<(u64, SpeedClock)>> = LazyLock::new(Default::default);
static ANCHOR: LazyLock<Instant> = LazyLock::new(Instant::now);
/// Desde quando o `Monitor` de cada sessão lê a tela: sinal dele só vale para o que aconteceu depois.
static WATCHERS: LazyLock<Mutex<HashMap<String, (Instant, u64)>>> = LazyLock::new(Default::default);

/// Põe a âncora do `uptime` agora; quem sobe o servidor chama uma vez, antes de tudo.
pub fn start_uptime() { LazyLock::force(&ANCHOR); }

/// Há quanto o servidor desta vida está de pé (a âncora nasce na subida, em `start_uptime`).
pub fn uptime() -> Duration { since_anchor(Instant::now()) }

fn since_anchor(at: Instant) -> Duration { at.saturating_duration_since(*ANCHOR) }
/// A hora de parede gravada na fila vira o relógio monotônico pela idade dela agora: a suspensão da máquina não
/// anda o `Instant` e deixaria a âncora fixa no futuro.
fn epoch_to_anchor(epoch: f64, now: Duration) -> Duration {
    now.saturating_sub(Duration::try_from_secs_f64(wall_now() - epoch).unwrap_or(Duration::ZERO))
}

fn speed<M: IntoIterator<Item = Measure>>(change: impl FnOnce(&mut SpeedClock, Duration) -> M) {
    let Some(telemetry) = installed() else { return };
    let epoch = telemetry.consent_epoch();
    let measures: Vec<Measure> = {
        let mut guard = SPEED.lock().unwrap_or_else(|e| e.into_inner());
        if guard.0 != epoch { guard.1.clear(); guard.0 = epoch; }
        change(&mut guard.1, since_anchor(Instant::now())).into_iter().collect()
    };
    for m in measures { telemetry.duration_in(epoch, m.event, with_pressure(m.dims), m.took); }
}

/// Marca do texto, só em memória: liga a linha confirmada na fila à mensagem que o dono mandou.
fn message_mark(text: &str) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    BuildHasherDefault::<DefaultHasher>::default().hash_one(text.trim())
}

/// Abertura do dono, antes do lançamento, do `started` da abertura. `worktree`: quanto a worktree nova levou, antes.
#[allow(clippy::too_many_arguments)]
pub fn speed_opened(name: &str, provider: Provider, surface: Surface, profile: Profile, worktree: Option<Duration>, opened_by: OpenedBy,
                    first_send: bool, started: Instant) {
    let session = Session { provider, surface };
    speed(|clock, _| {
        clock.opened(name, session, profile, worktree.is_some(), opened_by, first_send, since_anchor(started));
        clock.steps(name, worktree.map(|took| (OpenStep::Worktree, took)))
    });
}

/// As etapas do lançamento, na ordem; só contam na abertura do dono que ainda espera o lançamento.
pub fn speed_steps(name: &str, steps: impl IntoIterator<Item = (OpenStep, Duration)>) {
    speed(|clock, _| clock.steps(name, steps));
}

/// O lançamento da abertura voltou; `prewarm`: a reserva pré-aquecida foi adotada.
pub fn speed_launched(name: &str, prewarm: bool) { speed(|clock, now| { clock.launched(name, prewarm, now); None }); }

/// O servidor ligou no agente depois do lançamento (Codex com terminal: app-server do pane adotado).
pub fn speed_attached(name: &str) { speed(|clock, now| clock.attached(name, now)); }

pub fn speed_forget(name: &str) { speed(|clock, _| { clock.forget(name); None }); }

/// O relógio ainda não tem modelo e esforço da sessão: quem escreve lê o spec uma vez.
pub fn speed_needs_profile(name: &str) -> bool {
    installed().is_some() && !SPEED.lock().unwrap_or_else(|e| e.into_inner()).1.has_profile(name)
}

/// Mensagem do dono pela API; comando (`/cost`) não tem resposta para medir.
pub fn speed_touch(name: &str, provider: Provider, surface: Surface, profile: Option<Profile>, text: &str) {
    if text.trim_start().starts_with('/') { return; }
    speed(|clock, now| { clock.touch(name, Session { provider, surface }, profile, message_mark(text), now); None });
}

/// O envio da mensagem foi recusado.
pub fn speed_untouch(name: &str, text: &str) { speed(|clock, _| { clock.untouch(name, message_mark(text)); None }); }

/// Barato e sem o motor: quem paga para juntar o sinal (fila) pergunta antes.
pub fn speed_knows(name: &str) -> bool {
    installed().is_some() && SPEED.lock().unwrap_or_else(|e| e.into_inner()).1.knows(name)
}

/// Quem paga para ler a tela pergunta antes.
pub fn speed_awaits_ready(name: &str) -> bool {
    installed().is_some() && SPEED.lock().unwrap_or_else(|e| e.into_inner()).1.awaits_ready(name)
}

/// Pronta vista por quem observa a sessão desde sempre (ator do runtime, captura dos outros com terminal).
pub fn speed_ready(name: &str) { speed(|clock, now| clock.ready(name, Duration::ZERO, now)); }

/// Linha da fila confirmada no agente, despachada a ele em `sent` (hora de parede da tentativa, `row_clock`): a espera
/// na fila com o agente ocupado não entra no `first_reply`. `text` só decide se é recado
/// de outra sessão ou comando e não sai daqui.
pub fn speed_delivered(name: &str, text: &str, steered: bool, sent: Option<f64>) {
    if text.trim_start().starts_with('/') { return; }
    speed(|clock, now| {
        let sent = sent.map_or(now, |epoch| epoch_to_anchor(epoch, now));
        clock.delivered(name, message_mark(text), RELAY.is_match(text), steered, sent, now)
    });
}

/// Primeiro texto da resposta visto pelo ator do runtime.
pub fn speed_replied(name: &str) { speed(|clock, now| clock.replied(name, Duration::ZERO, now)); }

/// O `Monitor` `owner` da sessão nasceu (só existe com a conversa aberta num app).
pub fn speed_watch(name: &str, owner: u64) {
    WATCHERS.lock().unwrap_or_else(|e| e.into_inner()).insert(name.to_owned(), (Instant::now(), owner));
}

/// O `Monitor` acabou; o que já o substituiu fica.
pub fn speed_unwatch(name: &str, owner: u64) {
    let mut watchers = WATCHERS.lock().unwrap_or_else(|e| e.into_inner());
    if watchers.get(name).is_some_and(|(_, current)| *current == owner) { watchers.remove(name); }
}

fn watched_since(name: &str) -> Option<Duration> {
    WATCHERS.lock().unwrap_or_else(|e| e.into_inner()).get(name).map(|(since, _)| since_anchor(*since))
}

/// Pronta e primeiro texto vistos pelo `Monitor`: só valem para o que aconteceu depois de ele começar a ler.
pub fn speed_ready_seen(name: &str) {
    let Some(since) = watched_since(name) else { return };
    speed(|clock, now| clock.ready(name, since, now));
}

pub fn speed_replied_seen(name: &str) {
    let Some(since) = watched_since(name) else { return };
    speed(|clock, now| clock.replied(name, since, now));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telemetry_only_owner_sessions_are_in_the_turn_clock() {
        super::super::installed_for_test();
        assert!(!speed_knows("turno-de-fora"));
        speed_touch("turno-do-dono", Provider::Codex, Surface::Headless, None, "oi");
        assert!(speed_knows("turno-do-dono"), "mensagem do dono põe a sessão no relógio");
    }
}
