//! Relógio das medidas de velocidade, em memória: abertura até pronta (e as etapas do fim dela), abertura até o
//! primeiro recado entregue, envio até a confirmação no agente e entrega até a primeira resposta. O tempo é
//! monotônico, contado de uma âncora do processo (`Duration`); quem chama conta as `Measure` devolvidas.
use std::collections::HashMap;
use std::time::Duration;

use crate::events::{Code, Dims, Event, OpenStep, OpenedBy, Provider, Surface};

/// Espera máxima por um sinal; passou disso a medida cai (a faixa já seria `ge30s`).
const WAIT: Duration = Duration::from_secs(600);
/// Sessão sem abertura nem mensagem do dono por mais que isto sai do relógio.
const KNOWN_FOR: Duration = Duration::from_secs(24 * 3600);
const CAP: usize = 1024;
/// O observador (o chat aberto que lê a tela) que começou depois disto da abertura não mede a abertura.
const GRACE: Duration = Duration::from_secs(10);
/// Confirmação que chega depois disto do envio é a conferência do fim do turno: a resposta já passou.
const FRESH: Duration = Duration::from_secs(15);

#[derive(Debug, PartialEq)]
pub struct Measure { pub event: Event, pub dims: Dims, pub took: Duration }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Session { pub provider: Provider, pub surface: Surface }

impl Session {
    fn dims(self) -> Dims { Dims::new().with("provider", self.provider).with("surface", self.surface) }

    /// `opened_by` separa as etapas das aberturas da pessoa das que um agente pediu, como o `session_ready`.
    fn step(self, opened_by: OpenedBy, step: OpenStep, took: Duration) -> Measure {
        Measure { event: Event::SessionOpenStep, dims: self.dims().with("opened_by", opened_by).with("step", step), took }
    }
}

/// Modelo e esforço da sessão, já nas listas fechadas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile { pub model: Code, pub effort: Code }

/// `launched`: fim do lançamento; `agent_up`: o servidor ligou no agente depois dele (só o Codex com terminal avisa).
struct Open { started: Duration, opened_by: OpenedBy, ready: bool, first_send: bool, worktree: bool, prewarm: bool,
    launched: Option<Duration>, agent_up: Option<Duration> }

/// `owner_sends`: marcas do texto das mensagens do dono ainda não entregues; só a entrega de uma delas arma
/// `delivered` (envio dela) para a primeira resposta. `launching`: a abertura do dono ainda não voltou do lançamento
/// (a sem terminal pode ficar pronta dentro dele, e as etapas ainda valem).
struct Known { session: Session, profile: Option<Profile>, seen: Duration, open: Option<Open>, owner_sends: Vec<u64>,
    delivered: Option<Duration>, last_text: Option<Duration>, launching: Option<OpenedBy> }

/// Só sessões abertas ou escritas pelo dono entram (`opened`, `touch`); sinal de outra sessão é ignorado.
#[derive(Default)]
pub struct SpeedClock(HashMap<String, Known>);

impl SpeedClock {
    /// Abertura do dono, antes do lançamento. `first_send`: aberta por agente sem prompt inicial, espera o primeiro recado.
    #[allow(clippy::too_many_arguments)]
    pub fn opened(&mut self, name: &str, session: Session, profile: Profile, worktree: bool, opened_by: OpenedBy, first_send: bool, started: Duration) {
        self.make_room(started);
        let open = Some(Open { started, opened_by, ready: false, first_send, worktree, prewarm: false, launched: None, agent_up: None });
        self.0.insert(name.to_owned(), Known { session, profile: Some(profile), seen: started, open, owner_sends: Vec::new(), delivered: None,
            last_text: None, launching: Some(opened_by) });
    }

    /// O lançamento da abertura voltou; `prewarm`: a reserva pré-aquecida foi adotada (já nasce pronta).
    pub fn launched(&mut self, name: &str, prewarm: bool, now: Duration) {
        let Some(known) = self.0.get_mut(name) else { return };
        known.launching = None;
        let Some(open) = known.open.as_mut().filter(|open| !open.ready) else { return };
        open.launched = Some(now);
        open.prewarm = prewarm;
    }

    /// Etapas do lançamento (e a worktree, antes dele): só na abertura do dono que ainda não voltou do lançamento.
    pub fn steps(&mut self, name: &str, steps: impl IntoIterator<Item = (OpenStep, Duration)>) -> Vec<Measure> {
        let Some((known, by)) = self.0.get(name).and_then(|k| Some((k, k.launching?))) else { return Vec::new() };
        steps.into_iter().filter(|(_, took)| *took <= WAIT).map(|(step, took)| known.session.step(by, step, took)).collect()
    }

    /// O servidor ligou no agente depois do lançamento: `agent_up` uma vez, se a abertura ainda espera.
    pub fn attached(&mut self, name: &str, now: Duration) -> Vec<Measure> {
        let Some(known) = self.0.get_mut(name) else { return Vec::new() };
        let Some(open) = known.open.as_mut().filter(|open| !open.ready && open.agent_up.is_none()) else { return Vec::new() };
        let Some(launched) = open.launched else { return Vec::new() };
        open.agent_up = Some(now);
        let took = now.saturating_sub(launched);
        if took > WAIT { return Vec::new(); }
        vec![known.session.step(open.opened_by, OpenStep::AgentUp, took)]
    }

    /// A abertura falhou.
    pub fn forget(&mut self, name: &str) { self.0.remove(name); }

    /// Mensagem do dono pela API, pela marca do texto: a entrega dela mede a primeira resposta.
    /// `profile`: lido de novo só quando o relógio ainda não o tem (`has_profile`).
    pub fn touch(&mut self, name: &str, session: Session, profile: Option<Profile>, message: u64, now: Duration) {
        if !self.0.contains_key(name) { self.make_room(now); }
        let known = self.0.entry(name.to_owned())
            .or_insert(Known { session, profile: None, seen: now, open: None, owner_sends: Vec::new(), delivered: None, last_text: None, launching: None });
        known.session = session;
        if profile.is_some() { known.profile = profile; }
        known.seen = now;
        if known.owner_sends.len() >= 8 { known.owner_sends.remove(0); }
        known.owner_sends.push(message);
    }

    /// O envio dessa mensagem foi recusado: a marca dela sai.
    pub fn untouch(&mut self, name: &str, message: u64) {
        let Some(known) = self.0.get_mut(name) else { return };
        if let Some(at) = known.owner_sends.iter().rposition(|m| *m == message) { known.owner_sends.remove(at); }
    }

    pub fn knows(&self, name: &str) -> bool { self.0.contains_key(name) }

    pub fn has_profile(&self, name: &str) -> bool { self.0.get(name).is_some_and(|k| k.profile.is_some()) }

    /// Quem paga para ler a tela pergunta antes.
    pub fn awaits_ready(&self, name: &str) -> bool { self.0.get(name).and_then(|k| k.open.as_ref()).is_some_and(|open| !open.ready) }

    /// A sessão aceitou a primeira mensagem (agente de pé): `session_ready` uma vez por abertura. `since`: desde quando
    /// quem deu o sinal observava; observador que nasceu bem depois da abertura não a mede.
    /// Junto vai a etapa `ready_wait`, do lançamento (ou do `agent_up`) até aqui.
    pub fn ready(&mut self, name: &str, since: Duration, now: Duration) -> Vec<Measure> {
        let Some(known) = self.0.get_mut(name) else { return Vec::new() };
        let Some(open) = known.open.as_mut().filter(|open| !open.ready) else { return Vec::new() };
        open.ready = true;
        let (took, late, opened_by) = (now.saturating_sub(open.started), since > open.started + GRACE, open.opened_by);
        let mut dims = known.session.dims().with("opened_by", open.opened_by).with("prewarm", open.prewarm).with("worktree", open.worktree);
        if let Some(profile) = known.profile { dims = dims.with("model", profile.model); }
        let wait = open.agent_up.or(open.launched).filter(|_| !open.prewarm).map(|from| now.saturating_sub(from));
        if !open.first_send { known.open = None; }
        if took > WAIT || late { return Vec::new(); }
        let mut measures = vec![Measure { event: Event::SessionReady, dims, took }];
        measures.extend(wait.map(|wait| known.session.step(opened_by, OpenStep::ReadyWait, wait)));
        measures
    }

    /// Mensagem enviada em `sent` e confirmada no agente agora. Recado de outra sessão fecha o `session_first_send`.
    /// A primeira resposta só arma com mensagem do dono, sem orientação no meio do turno, confirmada logo depois do
    /// envio e sem texto do agente desde o envio (senão a confirmação é a conferência de depois da resposta).
    /// A mensagem do dono confirmada logo depois do envio também dá `send_ack`: do envio à confirmação, a parte do Hangar.
    pub fn delivered(&mut self, name: &str, message: u64, from_session: bool, steered: bool, sent: Duration, now: Duration) -> Vec<Measure> {
        let Some(known) = self.0.get_mut(name) else { return Vec::new() };
        let mut measures = Vec::new();
        if let Some(at) = known.owner_sends.iter().position(|m| *m == message) {
            known.owner_sends.remove(at);
            let prompt = sent <= now && now - sent <= FRESH;
            if !steered && prompt { measures.push(Measure { event: Event::SendAck, dims: known.session.dims(), took: now - sent }); }
            let fresh = prompt && known.last_text.is_none_or(|text| text < sent);
            if !steered && fresh && known.delivered.is_none_or(|at| now.saturating_sub(at) > WAIT) { known.delivered = Some(sent); }
        }
        let Some(open) = known.open.as_mut().filter(|open| open.first_send && from_session) else { return measures };
        open.first_send = false;
        let took = now.saturating_sub(open.started);
        if open.ready { known.open = None; }
        if took <= WAIT { measures.push(Measure { event: Event::SessionFirstSend, dims: known.session.dims(), took }); }
        measures
    }

    /// Texto da resposta na tela: `first_reply` da entrega armada, uma vez. `since` como em `ready`.
    pub fn replied(&mut self, name: &str, since: Duration, now: Duration) -> Option<Measure> {
        let known = self.0.get_mut(name)?;
        known.last_text = Some(now);
        let sent = known.delivered.take()?;
        let took = now.saturating_sub(sent);
        let mut dims = known.session.dims();
        if let Some(profile) = known.profile { dims = dims.with("model", profile.model).with("effort", profile.effort); }
        (took <= WAIT && since <= sent).then(|| Measure { event: Event::FirstReply, dims, took })
    }

    /// O consentimento mudou: nada medido antes entra no período novo.
    pub fn clear(&mut self) { self.0.clear(); }

    // ponytail: varredura inteira só no teto; cheio de sessões vivas, recomeça vazio.
    fn make_room(&mut self, now: Duration) {
        if self.0.len() < CAP { return; }
        self.0.retain(|_, known| now.saturating_sub(known.seen) <= KNOWN_FOR);
        if self.0.len() >= CAP { self.0.clear(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE: Session = Session { provider: Provider::Claude, surface: Surface::Terminal };
    const CODEX: Session = Session { provider: Provider::Codex, surface: Surface::Headless };
    const CODEX_TERM: Session = Session { provider: Provider::Codex, surface: Surface::Terminal };
    const ZERO: Duration = Duration::ZERO;
    const OPUS: Profile = Profile { model: Code::fixed("opus"), effort: Code::fixed("high") };

    fn ms(ms: u64) -> Duration { Duration::from_millis(ms) }
    fn measure(event: Event, dims: Dims, took: u64) -> Measure { Measure { event, dims, took: ms(took) } }
    fn codex() -> Dims { Dims::new().with("provider", Provider::Codex).with("surface", Surface::Headless) }
    fn open(clock: &mut SpeedClock, name: &str, session: Session, by: OpenedBy, first_send: bool, at: u64) {
        clock.opened(name, session, OPUS, false, by, first_send, ms(at));
    }
    fn events(measures: &[Measure]) -> Vec<Event> { measures.iter().map(|m| m.event).collect() }

    #[test]
    fn ready_counts_once_from_the_open_with_who_opened_and_what() {
        let mut clock = SpeedClock::default();
        assert!(clock.ready("a", ZERO, ms(10)).is_empty(), "sessão que o dono não abriu não conta");
        clock.opened("a", CLAUDE, OPUS, true, OpenedBy::Person, false, ms(1_000));
        assert!(clock.awaits_ready("a"));
        assert_eq!(clock.ready("a", ZERO, ms(3_500)), [measure(Event::SessionReady, Dims::new().with("provider", Provider::Claude)
            .with("surface", Surface::Terminal).with("opened_by", OpenedBy::Person).with("prewarm", false).with("worktree", true)
            .with("model", Code::fixed("opus")), 2_500)]);
        assert!(clock.ready("a", ZERO, ms(4_000)).is_empty(), "uma vez por abertura");
        assert!(!clock.awaits_ready("a"));
    }

    #[test]
    fn the_steps_after_the_launch_split_the_wait() {
        let mut clock = SpeedClock::default();
        open(&mut clock, "cx", CODEX_TERM, OpenedBy::Person, false, 0);
        clock.launched("cx", false, ms(800));
        assert_eq!(clock.attached("cx", ms(4_800)), [CODEX_TERM.step(OpenedBy::Person, OpenStep::AgentUp, ms(4_000))], "do lançamento ao app-server adotado");
        assert!(clock.attached("cx", ms(5_000)).is_empty(), "uma vez");
        let ready = clock.ready("cx", ZERO, ms(6_000));
        assert_eq!(events(&ready), [Event::SessionReady, Event::SessionOpenStep]);
        assert_eq!(ready[1], CODEX_TERM.step(OpenedBy::Person, OpenStep::ReadyWait, ms(1_200)), "do agente ligado até aceitar mensagem");
        assert_eq!(ready[0].took, ms(6_000));
    }

    #[test]
    fn launch_steps_count_only_for_an_open_still_launching() {
        let mut clock = SpeedClock::default();
        assert!(clock.steps("x", [(OpenStep::CreateTerminal, ms(10))]).is_empty(), "reserva pré-aquecida ou sessão de fora");
        open(&mut clock, "x", CODEX_TERM, OpenedBy::Person, false, 0);
        assert_eq!(clock.steps("x", [(OpenStep::Account, ms(30)), (OpenStep::CreateTerminal, ms(700))]),
            [CODEX_TERM.step(OpenedBy::Person, OpenStep::Account, ms(30)), CODEX_TERM.step(OpenedBy::Person, OpenStep::CreateTerminal, ms(700))]);
        clock.launched("x", false, ms(800));
        assert!(clock.steps("x", [(OpenStep::CreateTerminal, ms(10))]).is_empty(), "depois do lançamento não repete");
        open(&mut clock, "sem-terminal", CODEX, OpenedBy::Person, false, 0);
        assert!(!clock.ready("sem-terminal", ZERO, ms(900)).is_empty(), "pronta dentro do lançamento");
        assert_eq!(clock.steps("sem-terminal", [(OpenStep::Validate, ms(5))]).len(), 1, "as etapas ainda contam");
    }

    #[test]
    fn a_prewarmed_open_is_ready_with_no_wait_step() {
        let mut clock = SpeedClock::default();
        open(&mut clock, "p", CODEX, OpenedBy::Person, false, 0);
        clock.launched("p", true, ms(40));
        let ready = clock.ready("p", ZERO, ms(40));
        assert_eq!(events(&ready), [Event::SessionReady]);
        assert_eq!(ready[0].dims, codex().with("opened_by", OpenedBy::Person).with("prewarm", true).with("worktree", false).with("model", Code::fixed("opus")));
    }

    #[test]
    fn a_launch_without_an_agent_signal_waits_from_the_launch() {
        let mut clock = SpeedClock::default();
        open(&mut clock, "k", CLAUDE, OpenedBy::Person, false, 0);
        assert!(clock.attached("k", ms(10)).is_empty(), "sem lançamento não há agente ligado");
        clock.launched("k", false, ms(1_000));
        assert_eq!(clock.ready("k", ZERO, ms(3_000))[1], CLAUDE.step(OpenedBy::Person, OpenStep::ReadyWait, ms(2_000)));
    }

    #[test]
    fn ready_after_the_wait_or_from_a_late_observer_does_not_count() {
        let mut clock = SpeedClock::default();
        open(&mut clock, "a", CLAUDE, OpenedBy::Person, false, 0);
        assert!(clock.ready("a", ZERO, ms(601_000)).is_empty());
        open(&mut clock, "b", CLAUDE, OpenedBy::Agent, false, 0);
        assert!(clock.ready("b", ms(120_000), ms(121_000)).is_empty(), "o chat aberto 2 min depois não mede a abertura");
        assert!(!clock.awaits_ready("b"));
    }

    #[test]
    fn a_failed_open_leaves_the_clock() {
        let mut clock = SpeedClock::default();
        open(&mut clock, "a", CODEX, OpenedBy::Person, false, 0);
        clock.forget("a");
        assert!(!clock.knows("a"));
    }

    #[test]
    fn first_send_waits_for_a_relay_of_another_session() {
        let mut clock = SpeedClock::default();
        open(&mut clock, "filha", CODEX, OpenedBy::Agent, true, 0);
        assert!(!clock.ready("filha", ZERO, ms(1_000)).is_empty());
        assert!(clock.delivered("filha", 1, false, false, ms(2_000), ms(2_000)).is_empty(), "mensagem da pessoa não fecha o primeiro recado");
        assert_eq!(clock.delivered("filha", 1, true, false, ms(7_000), ms(7_000)), [measure(Event::SessionFirstSend, codex(), 7_000)]);
        assert!(clock.delivered("filha", 1, true, false, ms(8_000), ms(8_000)).is_empty(), "só o primeiro recado");
    }

    #[test]
    fn first_send_only_for_who_waits_for_it() {
        let mut clock = SpeedClock::default();
        open(&mut clock, "p", CODEX, OpenedBy::Person, false, 0);
        open(&mut clock, "prompt", CODEX, OpenedBy::Agent, false, 0);
        assert!(clock.delivered("p", 1, true, false, ms(1_000), ms(1_000)).is_empty());
        assert!(clock.delivered("prompt", 1, true, false, ms(1_000), ms(1_000)).is_empty(), "prompt inicial não passa pela fila");
    }

    #[test]
    fn first_reply_runs_from_the_owner_message_sent_to_the_first_text() {
        let mut clock = SpeedClock::default();
        clock.delivered("velha", 1, false, false, ms(0), ms(0));
        assert_eq!(clock.replied("velha", ZERO, ms(100)), None, "sessão desconhecida não mede");
        clock.touch("velha", CODEX, None, 1, ms(500));
        assert_eq!(clock.delivered("velha", 1, false, false, ms(1_000), ms(1_200)), [measure(Event::SendAck, codex(), 200)],
            "do envio à confirmação: a parte do Hangar");
        assert_eq!(clock.replied("velha", ZERO, ms(3_000)), Some(measure(Event::FirstReply, codex(), 2_000)), "do envio ao primeiro texto");
        assert_eq!(clock.replied("velha", ZERO, ms(3_100)), None, "o resto da prévia não conta de novo");
    }

    #[test]
    fn first_reply_says_the_model_and_effort_when_known() {
        let mut clock = SpeedClock::default();
        assert!(!clock.has_profile("s"));
        clock.touch("s", CODEX, Some(OPUS), 1, ms(0));
        assert!(clock.has_profile("s"));
        clock.touch("s", CODEX, None, 2, ms(10));
        clock.delivered("s", 2, false, false, ms(10), ms(20));
        let reply = clock.replied("s", ZERO, ms(1_000)).unwrap();
        assert_eq!(reply.dims, codex().with("model", Code::fixed("opus")).with("effort", Code::fixed("high")), "o perfil lido antes fica");
    }

    #[test]
    fn a_delivery_that_is_not_an_owner_message_does_not_arm_the_reply() {
        let mut clock = SpeedClock::default();
        clock.touch("s", CLAUDE, None, 1, ms(0));
        clock.delivered("s", 1, false, false, ms(100), ms(200));
        clock.replied("s", ZERO, ms(300));
        assert!(clock.delivered("s", 1, false, false, ms(1_000), ms(1_100)).is_empty(), "sem mensagem do dono não há confirmação");
        assert_eq!(clock.replied("s", ZERO, ms(2_000)), None, "segunda entrega sem mensagem do dono (convidado, comando, vida anterior)");
    }

    #[test]
    fn steer_stale_and_already_answered_deliveries_do_not_arm_the_reply() {
        let mut clock = SpeedClock::default();
        clock.touch("s", CLAUDE, None, 1, ms(0));
        assert!(clock.delivered("s", 1, false, true, ms(100), ms(150)).is_empty(), "orientação no meio do turno não confirma");
        assert_eq!(clock.replied("s", ZERO, ms(200)), None, "orientação no meio do turno");
        clock.touch("s", CLAUDE, None, 1, ms(1_000));
        assert!(clock.delivered("s", 1, false, false, ms(1_000), ms(60_000)).is_empty(), "confirmada no fim do turno não é a entrega");
        assert_eq!(clock.replied("s", ZERO, ms(61_000)), None, "confirmada muito depois do envio: a resposta já passou");
        clock.touch("s", CLAUDE, None, 1, ms(70_000));
        clock.replied("s", ZERO, ms(70_500));
        assert_eq!(events(&clock.delivered("s", 1, false, false, ms(70_000), ms(71_000))), [Event::SendAck], "a entrega em si foi rápida");
        assert_eq!(clock.replied("s", ZERO, ms(72_000)), None, "texto visto depois do envio e antes da confirmação");
        clock.touch("s", CLAUDE, None, 1, ms(80_000));
        clock.delivered("s", 1, false, false, ms(80_000), ms(80_100));
        assert_eq!(clock.replied("s", ZERO, ms(700_000)), None, "entrega sem resposta em 10 min caiu");
    }

    #[test]
    fn only_the_owner_message_itself_arms_the_reply() {
        let mut clock = SpeedClock::default();
        clock.touch("s", CLAUDE, None, 7, ms(0));
        clock.delivered("s", 9, false, false, ms(100), ms(200));
        assert_eq!(clock.replied("s", ZERO, ms(300)), None, "linha confirmada de outra mensagem (convidado, recado) não arma");
        clock.touch("s", CLAUDE, None, 8, ms(1_000));
        clock.delivered("s", 8, false, false, ms(1_000), ms(1_100));
        assert!(clock.replied("s", ZERO, ms(2_000)).is_some(), "a do dono continua valendo");
    }

    #[test]
    fn a_refused_send_leaves_no_mark() {
        let mut clock = SpeedClock::default();
        clock.touch("s", CLAUDE, None, 7, ms(0));
        clock.untouch("s", 7);
        assert!(clock.delivered("s", 7, false, false, ms(100), ms(200)).is_empty());
        assert_eq!(clock.replied("s", ZERO, ms(300)), None);
    }

    #[test]
    fn a_send_time_after_now_is_dropped() {
        let mut clock = SpeedClock::default();
        clock.touch("s", CLAUDE, None, 1, ms(0));
        assert!(clock.delivered("s", 1, false, false, ms(5_000), ms(1_000)).is_empty(), "relógio de parede adiantado");
        assert_eq!(clock.replied("s", ZERO, ms(2_000)), None, "relógio de parede adiantado");
    }

    #[test]
    fn a_reply_seen_by_a_late_observer_does_not_count() {
        let mut clock = SpeedClock::default();
        clock.touch("s", CLAUDE, None, 1, ms(0));
        clock.delivered("s", 1, false, false, ms(1_000), ms(1_100));
        assert_eq!(clock.replied("s", ms(20_000), ms(21_000)), None, "a prévia só passou a ser lida 20 s depois");
    }

    #[test]
    fn the_map_never_grows_past_its_cap() {
        let mut clock = SpeedClock::default();
        for i in 0..(CAP + 10) { clock.touch(&i.to_string(), CLAUDE, None, 1, ms(0)); }
        assert!(clock.0.len() <= CAP);
    }
}
