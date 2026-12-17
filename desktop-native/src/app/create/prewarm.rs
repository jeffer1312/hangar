//! Reserva pré-aquecida: com a tela de nova conversa pronta para um Claude sem terminal, o servidor mantém um processo já
//! subido que a criação adota (`PUT/DELETE /api/sessions/prewarm`, `"prewarm"` no `POST /api/sessions`). Falha não aparece
//! na tela: vai só ao log.
use super::*;

/// Espera depois da última troca de escolha antes de pedir a reserva.
const DEBOUNCE: Duration = Duration::from_millis(150);
/// O servidor solta a reserva sem renovação em 90 s.
const RENEW: Duration = Duration::from_secs(30);
const TICK: Duration = Duration::from_millis(100);
/// Quando a tela não está visível (ex.: bandeja ou conversa fechada), reduz o ritmo de verificação.
const HIDDEN_TICK: Duration = Duration::from_secs(2);
/// Conta recusada por falta de login: confere de novo devagar, porque o login pode acontecer no terminal.
const RECHECK: Duration = Duration::from_secs(300);

enum TickNext { Stop, Fast, Slow }

/// O pedido de reserva: a máquina e o corpo da criação sem nome.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Want { pub(super) machine: String, pub(super) body: Value }

fn account(want: &Want) -> (String, Value) {
    (want.machine.clone(), want.body.get("config_dir").cloned().unwrap_or(Value::Null))
}

/// Recusas determinísticas deste pedido (fora de escopo, rota ausente, pasta inválida): não adianta
/// renovar a cada 30 s. Exclui 4xx transitórios (`401` na rotação de token, `408`, `409` de corrida/lock e `429`).
fn is_permanent_refusal(status: Option<u16>) -> bool {
    matches!(status, Some(400 | 403 | 404 | 405 | 422))
}

#[derive(Debug, PartialEq)]
pub(super) enum Step { Idle, Put, Release }

enum Refusal {
    /// Máquina e conta que o servidor recusou por falta de login, e quando.
    Account((String, Value), Duration),
    /// Pedido recusado definitivamente (4xx, ex.: `erro_prewarm_nao_suportado` com Memória ligada):
    /// não renova enquanto o pedido não mudar nem a tela sair e voltar.
    Request(Want),
}

/// Quando pedir, renovar e soltar; o tempo (decorrido desde a tela abrir) vem de fora, para o teste.
#[derive(Default)]
pub(super) struct Plan {
    want: Option<Want>, since: Option<Duration>, sent: Option<Duration>, held: Option<String>,
    refused: Option<Refusal>,
}

impl Plan {
    pub(super) fn step(&mut self, want: Option<Want>, now: Duration) -> Step {
        if want != self.want { (self.want, self.since, self.sent) = (want, Some(now), None); }
        // Sair da tela (onde se faz o login ou desliga a Memória), trocar de escolha ou a pausa longa conferem de novo.
        let clear = match &self.refused {
            Some(Refusal::Account(refused, at)) => now.saturating_sub(*at) >= RECHECK
                || self.want.as_ref().is_none_or(|w| account(w) != *refused),
            Some(Refusal::Request(refused)) => self.want.as_ref() != Some(refused),
            None => false,
        };
        if clear { self.refused = None; }
        // Sem pedido, ou o pedido em outra máquina: a reserva de lá não é trocada pelo PUT seguinte, sai antes.
        if self.held.is_some() && self.held.as_ref() != self.want.as_ref().map(|w| &w.machine) { self.held = None; return Step::Release; }
        let Some(want) = &self.want else { return Step::Idle };
        if self.refused.is_some() { return Step::Idle; }
        let due = match self.sent {
            None => self.since.is_some_and(|t| now.saturating_sub(t) >= DEBOUNCE),
            Some(t) => now.saturating_sub(t) >= RENEW,
        };
        if !due { return Step::Idle; }
        (self.sent, self.held) = (Some(now), Some(want.machine.clone()));
        Step::Put
    }

    /// A conta do pedido não tem login: o mesmo pedido seria recusado de novo.
    pub(super) fn refuse(&mut self, want: &Want, now: Duration) { self.refused = Some(Refusal::Account(account(want), now)); }

    /// O servidor recusou este pedido com 4xx (ex.: reserva não suportada): não renova até o pedido mudar ou a tela voltar.
    pub(super) fn refuse_request(&mut self, want: &Want) { self.refused = Some(Refusal::Request(want.clone())); }

    /// A criação vai levar a reserva: a renovação para antes do POST, e depois dele o pedido volta a esperar a pausa.
    pub(super) fn stop(&mut self) { (self.want, self.sent) = (None, None); }
}

pub(super) struct Reserve {
    plan: Plan,
    born: Instant,
    client: String,
    runtime: Arc<Runtime>,
    /// A máquina que pode ter uma reserva deste cliente, mesmo depois de o diálogo trocar de máquina.
    held: Option<Api>,
    /// A última reserva confirmada (pedido, id, nome).
    got: Option<(Want, String, String)>,
    /// O pedido de um `PUT` ainda em voo: se a pessoa enviar antes da resposta, o servidor pode esperá-lo e adotá-lo.
    pending: Option<Want>,
    seq: u64,
    /// O diálogo fechou (a entidade pode durar um pouco mais).
    pub(super) closed: bool,
    /// O `Hangar` da tela sem sessão ou do diálogo: a janela na bandeja esconde os dois.
    pub(super) host: Option<WeakEntity<Hangar>>,
}

impl Reserve {
    pub(super) fn new(runtime: Arc<Runtime>) -> Self {
        let mut raw = [0u8; 16];
        // Sem aleatório, telas diferentes dividiriam o mesmo cliente e soltariam a reserva uma da outra.
        if ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut raw).is_err() {
            crate::log_line("prewarm: sem número aleatório; cliente pelo pid e pela hora");
            let seed = format!("{}-{:?}", std::process::id(), std::time::SystemTime::now());
            raw.copy_from_slice(&ring::digest::digest(&ring::digest::SHA256, seed.as_bytes()).as_ref()[..16]);
        }
        let client = raw.iter().map(|b| format!("{b:02x}")).collect();
        Self { plan: Plan::default(), born: Instant::now(), client, runtime, held: None, got: None, pending: None, seq: 0, closed: false, host: None }
    }

    /// Solta a reserva deste cliente, inclusive a que ainda está subindo; a resposta de um PUT em voo deixa de valer.
    pub(super) fn release(&mut self) -> Option<JoinHandle<()>> {
        self.seq += 1;
        self.pending = None;
        let id = self.got.take().map(|(_, id, _)| id).unwrap_or_else(|| "-".into());
        let api = self.held.take()?;
        let client = self.client.clone();
        Some(self.runtime.spawn(async move {
            if let Err(error) = api.server_send_query(reqwest::Method::DELETE, &["sessions", "prewarm", &id], &[("client_id", &client)], None, 5).await {
                crate::log_line(&format!("prewarm-soltar: {}", error.detail));
            }
        }))
    }

    /// O id e o nome da reserva confirmada, se ela é deste mesmo pedido.
    pub(super) fn adoptable(&self, want: &Want) -> Option<(String, String)> {
        self.got.as_ref().filter(|(w, ..)| w == want).map(|(_, id, name)| (id.clone(), name.clone()))
    }

    /// O `client_id` do `PUT` ainda em voo para este mesmo pedido, quando a resposta ainda não voltou.
    pub(super) fn inflight_client(&self, want: &Want) -> Option<String> {
        self.pending.as_ref().filter(|w| *w == want).map(|_| self.client.clone())
    }

    /// A reserva foi (ou não) neste POST: a repetição não reenvia um id já adotado nem força o nome dele, e a resposta de
    /// um PUT em voo deixa de valer. A próxima confirmação chega depois da pausa.
    pub(super) fn stop(&mut self) { self.plan.stop(); self.got = None; self.pending = None; self.seq += 1; }
}

impl Drop for Reserve {
    // Toda saída da tela que solta a entidade (troca de máquina, criação concluída, conexão nova) solta a reserva.
    fn drop(&mut self) { drop(self.release()); }
}

impl NewSession {
    pub(super) fn start_prewarm(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            // Primeira verificação imediata na abertura da tela: não soma um tique inteiro antes do debounce.
            let mut wait = Duration::ZERO;
            loop {
                if !wait.is_zero() { cx.background_executor().timer(wait).await; }
                let Ok(next) = this.update(cx, |this, cx| this.prewarm_tick(cx)) else { break };
                wait = match next {
                    TickNext::Stop => break,
                    TickNext::Fast => TICK,
                    TickNext::Slow => HIDDEN_TICK,
                };
            }
        }).detach();
        let quit = cx.on_app_quit(|this, _| {
            let task = this.prewarm.release();
            async move { if let Some(task) = task { let _ = task.await; } }
        });
        self._subscriptions.push(quit);
    }

    /// Assim que as escolhas iniciais ficam prontas para criar, dispara a marcação do debounce sem esperar o próximo tique.
    pub(super) fn nudge_prewarm(&mut self, cx: &mut Context<Self>) {
        if !self.creating && !self.prewarm.closed && self.prewarm.plan.want.is_none() && self.can_create(cx) {
            // Adiado: quem chama pode estar dentro de uma atualização do Hangar (ver `prewarm_shown`).
            let this = cx.weak_entity();
            cx.defer(move |cx| { let _ = this.update(cx, |this, cx| this.prewarm_tick(cx)); });
        }
    }

    /// O pedido de reserva das escolhas atuais, ou `None` quando elas não admitem reserva (só Claude sem terminal, sem motor e
    /// sem worktree a criar).
    pub(super) fn prewarm_want(&self, cx: &App) -> Option<Want> {
        if self.scheduled || self.provider != "claude" || !self.headless || !self.engine.is_empty() || self.baton.is_some() || self.is_transfer()
            || self.new_branch || !self.branch.is_empty() || self.target().is_some() { return None; }
        let picked = self.picked.clone()?;
        let cwd = self.existing.clone().unwrap_or(picked);
        let mut body = self.open_body("", &cwd, "", cx);
        body.as_object_mut()?.remove("name");
        Some(Want { machine: self.link.api.identity(), body })
    }

    /// Lê o Hangar: chamar de dentro de uma atualização dele (as respostas desta tela chegam por ela) derruba o app.
    fn prewarm_shown(&self, cx: &mut Context<Self>) -> bool {
        if self.prewarm.closed { return false; }
        let Some(host) = &self.prewarm.host else { return true };
        let me = cx.entity_id();
        // Só a bandeja conta como escondida: perder o foco não (a pessoa volta da outra janela), e minimizar não se distingue
        // de estar coberta.
        host.upgrade().is_some_and(|host| {
            let host = host.read(cx);
            !host.window_tray.hidden && (!self.compact
                || host.new_chat_screen() && host.reopen.is_none() && host.new_chat.as_ref().is_some_and(|view| view.entity_id() == me))
        })
    }

    fn prewarm_tick(&mut self, cx: &mut Context<Self>) -> TickNext {
        if self.prewarm.closed {
            drop(self.prewarm.release());
            return TickNext::Stop;
        }
        // A criação em voo é dona da reserva: nem renova nem solta.
        if self.creating { return TickNext::Fast; }
        let shown = self.prewarm_shown(cx);
        let want = if !shown { None } else if !self.can_create(cx) { return TickNext::Fast; } else { self.prewarm_want(cx) };
        match self.prewarm.plan.step(want, self.prewarm.born.elapsed()) {
            Step::Idle => {}
            Step::Release => drop(self.prewarm.release()),
            Step::Put => self.prewarm_put(cx),
        }
        if shown { TickNext::Fast } else { TickNext::Slow }
    }

    fn prewarm_put(&mut self, cx: &mut Context<Self>) {
        let Some(want) = self.prewarm.plan.want.clone() else { return };
        let mut body = want.body.clone();
        body["client_id"] = json!(self.prewarm.client);
        self.prewarm.seq += 1;
        let seq = self.prewarm.seq;
        self.prewarm.pending = Some(want.clone());
        let api = self.link.api.clone();
        self.prewarm.held = Some(api.clone());
        let task = self.link.runtime.spawn(async move { api.server_send(reqwest::Method::PUT, &["sessions", "prewarm"], Some(body), 30).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, _| {
                if seq != this.prewarm.seq { return; }
                this.prewarm.pending = None;
                let Ok(result) = result else { return };
                let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
                this.prewarm.got = match result {
                    Ok(value) => text(&value, "id").zip(text(&value, "name")).map(|(id, name)| (want, id, name)),
                    Err(error) => {
                        crate::log_line(&format!("prewarm-pedir: {}", error.detail));
                        if error.code.as_deref() == Some("erro_conta_sem_login") {
                            let now = this.prewarm.born.elapsed();
                            this.prewarm.plan.refuse(&want, now);
                        } else if is_permanent_refusal(error.status) {
                            this.prewarm.plan.refuse_request(&want);
                        }
                        None
                    }
                };
            });
        }).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn want(machine: &str, cwd: &str) -> Option<Want> { Some(Want { machine: machine.into(), body: json!({"cwd": cwd}) }) }

    #[test]
    fn asks_only_after_the_choices_stay_still() {
        let (mut plan, t) = (Plan::default(), Duration::ZERO);
        assert_eq!(plan.step(want("m", "/a"), t), Step::Idle);
        assert_eq!(plan.step(want("m", "/a"), t + Duration::from_millis(149)), Step::Idle);
        // Outra pasta recomeça a espera.
        assert_eq!(plan.step(want("m", "/b"), t + Duration::from_millis(100)), Step::Idle);
        assert_eq!(plan.step(want("m", "/b"), t + Duration::from_millis(249)), Step::Idle);
        assert_eq!(plan.step(want("m", "/b"), t + Duration::from_millis(250)), Step::Put);
        assert_eq!(plan.step(want("m", "/b"), t + Duration::from_millis(400)), Step::Idle);
    }

    #[test]
    fn renews_every_30_seconds() {
        let (mut plan, t) = (Plan::default(), Duration::ZERO);
        plan.step(want("m", "/a"), t);
        assert_eq!(plan.step(want("m", "/a"), t + DEBOUNCE), Step::Put);
        assert_eq!(plan.step(want("m", "/a"), t + DEBOUNCE + Duration::from_millis(29_999)), Step::Idle);
        assert_eq!(plan.step(want("m", "/a"), t + DEBOUNCE + RENEW), Step::Put);
    }

    #[test]
    fn hiding_the_screen_releases_the_reserve() {
        let (mut plan, t) = (Plan::default(), Duration::ZERO);
        plan.step(want("m", "/a"), t);
        assert_eq!(plan.step(want("m", "/a"), t + DEBOUNCE), Step::Put);
        assert_eq!(plan.step(None, t + DEBOUNCE * 2), Step::Release);
        assert_eq!(plan.step(None, t + DEBOUNCE * 3), Step::Idle);
    }

    #[test]
    fn nothing_to_release_when_nothing_was_asked() {
        let (mut plan, t) = (Plan::default(), Duration::ZERO);
        plan.step(want("m", "/a"), t);
        assert_eq!(plan.step(None, t + Duration::from_millis(100)), Step::Idle);
    }

    #[test]
    fn other_machine_releases_the_old_then_waits() {
        let (mut plan, t) = (Plan::default(), Duration::ZERO);
        plan.step(want("m1", "/a"), t);
        assert_eq!(plan.step(want("m1", "/a"), t + DEBOUNCE), Step::Put);
        assert_eq!(plan.step(want("m2", "/a"), t + DEBOUNCE * 2), Step::Release);
        assert_eq!(plan.step(want("m2", "/a"), t + DEBOUNCE * 2 + Duration::from_millis(100)), Step::Idle);
        assert_eq!(plan.step(want("m2", "/a"), t + DEBOUNCE * 3), Step::Put);
    }

    #[test]
    fn stop_before_create_holds_the_renewal_and_keeps_the_reserve() {
        let (mut plan, t) = (Plan::default(), Duration::ZERO);
        plan.step(want("m", "/a"), t);
        assert_eq!(plan.step(want("m", "/a"), t + DEBOUNCE), Step::Put);
        plan.stop();
        // A criação falhou e a tela continua: pede de novo só depois da pausa, sem soltar a da mesma máquina.
        let back = t + RENEW * 2;
        assert_eq!(plan.step(want("m", "/a"), back), Step::Idle);
        assert_eq!(plan.step(want("m", "/a"), back + DEBOUNCE), Step::Put);
    }

    #[test]
    fn an_account_without_login_is_not_asked_again_until_another_is_chosen_or_the_screen_returns() {
        let (mut plan, t) = (Plan::default(), Duration::ZERO);
        let account = |dir: &str| Some(Want { machine: "m".into(), body: json!({"cwd": "/a", "config_dir": dir}) });
        plan.step(account("/semlogin"), t);
        assert_eq!(plan.step(account("/semlogin"), t + DEBOUNCE), Step::Put);
        plan.refuse(&account("/semlogin").unwrap(), t);
        assert_eq!(plan.step(account("/semlogin"), t + DEBOUNCE + RENEW), Step::Idle, "não renova a recusada");
        // Outra pasta na mesma conta também não pede.
        let other_cwd = Some(Want { machine: "m".into(), body: json!({"cwd": "/b", "config_dir": "/semlogin"}) });
        plan.step(other_cwd.clone(), t + RENEW * 2);
        assert_eq!(plan.step(other_cwd, t + RENEW * 2 + DEBOUNCE), Step::Idle);
        // Outra conta pede.
        plan.step(account("/logada"), t + RENEW * 3);
        assert_eq!(plan.step(account("/logada"), t + RENEW * 3 + DEBOUNCE), Step::Put);
        // De volta à recusada: o pedido sai uma vez (ela pode ter ganhado login); recusada de novo, para.
        plan.step(account("/semlogin"), t + RENEW * 4);
        assert_eq!(plan.step(account("/semlogin"), t + RENEW * 4 + DEBOUNCE), Step::Put);
        plan.refuse(&account("/semlogin").unwrap(), t);
        // Sair da tela (onde se faz o login) e voltar também confere de novo.
        assert_eq!(plan.step(None, t + RENEW * 5), Step::Release);
        plan.step(account("/semlogin"), t + RENEW * 6);
        assert_eq!(plan.step(account("/semlogin"), t + RENEW * 6 + DEBOUNCE), Step::Put);
    }

    #[test]
    fn a_refused_account_is_checked_again_after_a_long_pause() {
        let (mut plan, t) = (Plan::default(), Duration::ZERO);
        let semlogin = want("m", "/a");
        plan.step(semlogin.clone(), t);
        assert_eq!(plan.step(semlogin.clone(), t + DEBOUNCE), Step::Put);
        plan.refuse(&semlogin.clone().unwrap(), t + DEBOUNCE);
        assert_eq!(plan.step(semlogin.clone(), t + DEBOUNCE + RECHECK - TICK), Step::Idle);
        // O login pode ter sido feito no terminal com a tela aberta.
        assert_eq!(plan.step(semlogin.clone(), t + DEBOUNCE + RECHECK), Step::Put);
        assert_eq!(plan.step(semlogin, t + DEBOUNCE + RECHECK + TICK), Step::Idle);
    }

    #[test]
    fn a_refused_request_is_not_renewed_until_choices_change_or_the_screen_returns() {
        let (mut plan, t) = (Plan::default(), Duration::ZERO);
        let first = want("m", "/a");
        plan.step(first.clone(), t);
        assert_eq!(plan.step(first.clone(), t + DEBOUNCE), Step::Put);
        plan.refuse_request(&first.clone().unwrap());
        assert_eq!(plan.step(first.clone(), t + DEBOUNCE + RENEW), Step::Idle, "não renova após 4xx");
        assert_eq!(plan.step(first.clone(), t + DEBOUNCE + RECHECK * 10), Step::Idle, "segue quieto enquanto nada muda");
        // Trocar a escolha tenta de novo uma vez.
        let other = want("m", "/b");
        assert_eq!(plan.step(other.clone(), t + RECHECK * 10 + TICK), Step::Idle);
        assert_eq!(plan.step(other.clone(), t + RECHECK * 10 + TICK + DEBOUNCE), Step::Put);
        plan.refuse_request(&other.clone().unwrap());
        // Sair da tela (ex.: desligar a Memória nas Configurações) e voltar confere de novo.
        assert_eq!(plan.step(None, t + RECHECK * 11), Step::Release);
        assert_eq!(plan.step(other.clone(), t + RECHECK * 11 + TICK), Step::Idle);
        assert_eq!(plan.step(other, t + RECHECK * 11 + TICK + DEBOUNCE), Step::Put);
    }

    #[test]
    fn only_deterministic_4xx_statuses_stop_prewarm_renewal() {
        for status in [400, 403, 404, 405, 422] {
            assert!(is_permanent_refusal(Some(status)), "{status}");
        }
        // 401 (rotação de token), 408, 409 (lock/corrida de nome) e 429 seguem tentando.
        for status in [401, 408, 409, 429, 500, 503] {
            assert!(!is_permanent_refusal(Some(status)), "{status}");
        }
        assert!(!is_permanent_refusal(None));
    }

    #[test]
    fn stop_forgets_the_ticket_so_a_retry_goes_without_it() {
        let mut reserve = Reserve::new(Arc::new(Runtime::new().unwrap()));
        let asked = want("m", "/a").unwrap();
        reserve.got = Some((asked.clone(), "k1".into(), "reserva".into()));
        assert_eq!(reserve.adoptable(&asked), Some(("k1".into(), "reserva".into())));
        let seq = reserve.seq;
        reserve.stop();
        assert_eq!(reserve.adoptable(&asked), None);
        // A resposta de um PUT pedido antes não repõe o id já levado.
        assert_ne!(reserve.seq, seq);
    }

    #[test]
    fn inflight_client_matches_only_same_want_and_clears_on_stop() {
        let mut reserve = Reserve::new(Arc::new(Runtime::new().unwrap()));
        let asked = want("m", "/a").unwrap();
        let other = want("m", "/b").unwrap();
        assert_eq!(reserve.inflight_client(&asked), None);
        reserve.pending = Some(asked.clone());
        assert_eq!(reserve.inflight_client(&asked), Some(reserve.client.clone()));
        assert_eq!(reserve.inflight_client(&other), None, "outra pasta não adota o PUT em voo");
        reserve.stop();
        assert_eq!(reserve.inflight_client(&asked), None, "stop limpa a marca em voo");
    }
}
